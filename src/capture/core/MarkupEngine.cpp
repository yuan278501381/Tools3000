// ─────────────────────────────────────────────────────────────────────────────
// MarkupEngine.cpp — 截图标注引擎核心（元素生命周期、撤销栈、渲染缓存、通用手柄与注册表）
// ─────────────────────────────────────────────────────────────────────────────

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include "capture/core/MarkupEngineInternal.h"
#include "capture/core/MarkupTransform2D.h"
#include "capture/core/TextAnnotationHelper.h"
#include "capture/core/TextReplaceEngine.h"
#include "capture/core/MarkupInpaintPipeline.h"
#include "capture/core/MarkupCurveGeometry.h"
#include "capture/core/MarkupPathGeometry.h"
#include "capture/core/CaptureInteractionPolicy.h"
#include "capture/core/CaptureTextEditor.h"
#include "capture/core/CornerRadiusHelper.h"
#include "core/logger/Logger.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/TraceId.h"

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cmath>
#include <limits>
#include <mutex>
#include <windows.h>
#include <objidl.h>
#include <gdiplus.h>
#pragma comment(lib, "gdiplus.lib")
#include <opencv2/imgproc.hpp>
#include <opencv2/photo.hpp>

namespace tools3000::capture {

float sampleCanvasRegionLuminance(const cv::Mat& canvas, const cv::Rect& roiRect) {
    if (canvas.empty() || (canvas.channels() != 3 && canvas.channels() != 4)) {
        return 0.50f;
    }
    const cv::Rect bounds(0, 0, canvas.cols, canvas.rows);
    cv::Rect clipped = roiRect & bounds;
    if (clipped.width <= 0 || clipped.height <= 0) {
        if (roiRect.width > 0 && roiRect.height > 0) {
            const int w = std::min(roiRect.width, canvas.cols);
            const int h = std::min(roiRect.height, canvas.rows);
            const int cx = std::clamp(roiRect.x, 0, std::max(0, canvas.cols - w));
            const int cy = std::clamp(roiRect.y, 0, std::max(0, canvas.rows - h));
            clipped = cv::Rect(cx, cy, w, h) & bounds;
        }
        if (clipped.width <= 0 || clipped.height <= 0) {
            clipped = bounds;
        }
    }
    const cv::Scalar meanVal = cv::mean(canvas(clipped));
    const float b = static_cast<float>(meanVal[0]);
    const float g = static_cast<float>(meanVal[1]);
    const float r = static_cast<float>(meanVal[2]);
    const float lum = (0.299f * r + 0.587f * g + 0.114f * b) / 255.0f;
    return std::clamp(lum, 0.0f, 1.0f);
}

MarkupColor computeAdaptiveTextOutlineColor(const MarkupColor& textColor, float bgLuminance) {
    const float textLum = (0.299f * static_cast<float>(textColor.r) +
                           0.587f * static_cast<float>(textColor.g) +
                           0.114f * static_cast<float>(textColor.b)) / 255.0f;
    const MarkupColor darkOutline{15, 17, 23, 250};
    const MarkupColor lightOutline{255, 255, 255, 250};

    // 1. 极深色文字（如极客黑 #1E293B / 纯黑 #000000，亮度 < 0.22）：
    //    若使用深色描边会导致描边与字芯完全融为一团黑影，且在深色背景上彻底不可见，因此恒定采用纯白高反差描边
    if (textLum < 0.22f) {
        return lightOutline;
    }

    // 2. 极亮浅色/纯白文字（如纯白 #FFFFFF 或高明度浅粉彩，亮度 > 0.78）：
    //    若使用白色描边会导致文字边缘发胖糊化，且在浅色背景上不可见，因此恒定采用曜石黑高反差描边
    if (textLum > 0.78f) {
        return darkOutline;
    }

    // 3. 彩色及中等亮度文字（红/橙/黄/绿/蓝/紫等，0.22 <= textLum <= 0.78）：
    //    严格基于底层背景亮度自动反色：深色背景 (bgLuminance < 0.50f) 配纯白高光描边，浅色背景配曜石黑沉稳描边
    return (bgLuminance < 0.50f) ? lightOutline : darkOutline;
}

MarkupColor resolveTextOutlineColor(const MarkupColor& textColor,
                                    const MarkupColor& outlineColor,
                                    const cv::Mat& canvas,
                                    const cv::Rect& textRect,
                                    bool withBackdrop,
                                    bool hasCustomFill,
                                    const MarkupColor& customFillColor) {
    if (!outlineColor.isAuto()) {
        const uint8_t a = outlineColor.a > 0 ? outlineColor.a : 250;
        return MarkupColor{outlineColor.r, outlineColor.g, outlineColor.b, a};
    }

    float bgLum = sampleCanvasRegionLuminance(canvas, textRect);
    if (hasCustomFill && customFillColor.a > 0) {
        const float fillLum = (0.299f * static_cast<float>(customFillColor.r) +
                               0.587f * static_cast<float>(customFillColor.g) +
                               0.114f * static_cast<float>(customFillColor.b)) / 255.0f;
        const float fillAlpha = static_cast<float>(customFillColor.a) / 255.0f;
        bgLum = bgLum * (1.0f - fillAlpha) + fillLum * fillAlpha;
    } else if (withBackdrop) {
        const float textLum = (0.299f * static_cast<float>(textColor.r) +
                               0.587f * static_cast<float>(textColor.g) +
                               0.114f * static_cast<float>(textColor.b)) / 255.0f;
        const float capsuleLum = (textLum > 0.45f) ? 0.08f : 0.96f;
        const float capsuleAlpha = (textLum > 0.45f) ? (190.0f / 255.0f) : (200.0f / 255.0f);
        bgLum = bgLum * (1.0f - capsuleAlpha) + capsuleLum * capsuleAlpha;
    }
    return computeAdaptiveTextOutlineColor(textColor, bgLum);
}

} // namespace tools3000::capture

namespace tools3000::capture {

using namespace markup_detail;

namespace {
    std::mutex g_gdiPlusMutex;
    ULONG_PTR g_gdiPlusToken = 0;
} // namespace

namespace markup_detail {
    std::vector<cv::Point> generateSmoothSpline(const std::vector<cv::Point>& pts, int stepsPerSegment) {
        if (pts.size() < 3) return pts;

        std::vector<cv::Point> cleanPts;
        cleanPts.reserve(pts.size());
        for (const auto& p : pts) {
            if (cleanPts.empty() || cleanPts.back() != p) {
                cleanPts.push_back(p);
            }
        }
        if (cleanPts.size() < 3) return pts;

        std::vector<cv::Point> extended(cleanPts.size() + 2);
        extended[0] = cleanPts[0] - (cleanPts[1] - cleanPts[0]);
        for (size_t i = 0; i < cleanPts.size(); ++i) extended[i + 1] = cleanPts[i];
        extended[extended.size() - 1] = cleanPts.back() + (cleanPts.back() - cleanPts[cleanPts.size() - 2]);

        std::vector<cv::Point> smoothPts;
        smoothPts.reserve((cleanPts.size() - 1) * stepsPerSegment + 1);

        for (size_t i = 1; i < extended.size() - 2; ++i) {
            cv::Point2f p0 = extended[i - 1], p1 = extended[i], p2 = extended[i + 1], p3 = extended[i + 2];
            const int limit = (i == extended.size() - 3) ? (stepsPerSegment + 1) : stepsPerSegment;
            for (int t_i = 0; t_i < limit; ++t_i) {
                float t = static_cast<float>(t_i) / stepsPerSegment;
                float t2 = t * t;
                float t3 = t2 * t;
                float x = 0.5f * ((2.0f * p1.x) + (-p0.x + p2.x) * t + (2.0f * p0.x - 5.0f * p1.x + 4.0f * p2.x - p3.x) * t2 + (-p0.x + 3.0f * p1.x - 3.0f * p2.x + p3.x) * t3);
                float y = 0.5f * ((2.0f * p1.y) + (-p0.y + p2.y) * t + (2.0f * p0.y - 5.0f * p1.y + 4.0f * p2.y - p3.y) * t2 + (-p0.y + 3.0f * p1.y - 3.0f * p2.y + p3.y) * t3);
                cv::Point pt(static_cast<int>(std::round(x)), static_cast<int>(std::round(y)));
                if (smoothPts.empty() || smoothPts.back() != pt) {
                    smoothPts.push_back(pt);
                }
            }
        }
        if (smoothPts.size() == 1) {
            smoothPts.push_back(cleanPts.back());
        }
        return smoothPts;
    }

    void ensureGdiplusStartup() {
        std::lock_guard lock(g_gdiPlusMutex);
        if (g_gdiPlusToken != 0) return;
        Gdiplus::GdiplusStartupInput input;
        ULONG_PTR token = 0;
        if (Gdiplus::GdiplusStartup(&token, &input, nullptr) == Gdiplus::Ok) {
            g_gdiPlusToken = token;
        }
    }


    bool isGdiplusStarted() noexcept {
        std::lock_guard lock(g_gdiPlusMutex);
        return g_gdiPlusToken != 0;
    }
} // namespace markup_detail

cv::Mat applyRoundedCorners(const cv::Mat& src, float radius) {
    if (src.empty() || radius <= 0.5f) {
        return src.clone();
    }

    const int w = src.cols;
    const int h = src.rows;
    const float r = (std::min)({radius, static_cast<float>(w) * 0.5f, static_cast<float>(h) * 0.5f});
    if (r <= 0.5f) {
        return src.clone();
    }

    cv::Mat dst;
    if (src.channels() == 4) {
        dst = src.clone();
    } else if (src.channels() == 3) {
        cv::cvtColor(src, dst, cv::COLOR_BGR2BGRA);
    } else {
        return src.clone();
    }

    const int intR = static_cast<int>(std::ceil(r));

    auto applyCorner = [&](int startX, int endX, int startY, int endY, float centerX, float centerY) {
        for (int y = startY; y < endY; ++y) {
            auto* row = dst.ptr<cv::Vec4b>(y);
            const float py = y + 0.5f;
            for (int x = startX; x < endX; ++x) {
                const float px = x + 0.5f;
                const float d = std::hypot(px - centerX, py - centerY);
                if (d > r + 0.5f) {
                    row[x][3] = 0;
                } else if (d > r - 0.5f) {
                    const float coverage = std::clamp(r + 0.5f - d, 0.0f, 1.0f);
                    row[x][3] = static_cast<uint8_t>(row[x][3] * coverage);
                }
            }
        }
    };

    // Top-Left corner
    applyCorner(0, intR, 0, intR, r, r);
    // Top-Right corner
    applyCorner(w - intR, w, 0, intR, w - r, r);
    // Bottom-Left corner
    applyCorner(0, intR, h - intR, h, r, h - r);
    // Bottom-Right corner
    applyCorner(w - intR, w, h - intR, h, w - r, h - r);

    return dst;
}

bool initializeMarkupTextRenderer() {
    std::lock_guard lock(g_gdiPlusMutex);
    if (g_gdiPlusToken != 0) return true;

    Gdiplus::GdiplusStartupInput input;
    ULONG_PTR token = 0;
    const auto status = Gdiplus::GdiplusStartup(&token, &input, nullptr);
    if (status != Gdiplus::Ok) {
        LOG_ERROR("GDI+ 文本渲染器初始化失败, status={}", static_cast<int>(status));
        return false;
    }
    g_gdiPlusToken = token;
    LOG_DEBUG("GDI+ 文本渲染器已初始化");
    return true;
}

void shutdownMarkupTextRenderer() {
    ULONG_PTR token = 0;
    {
        std::lock_guard lock(g_gdiPlusMutex);
        token = g_gdiPlusToken;
        g_gdiPlusToken = 0;
    }
    if (token != 0) {
        // Deliberately before FreeLibrary and without the mutex: GDI+ waits for
        // its helper thread during shutdown.
        Gdiplus::GdiplusShutdown(token);
        LOG_DEBUG("GDI+ 文本渲染器已关闭");
    }
}

static std::atomic<uint32_t> g_elementIdCounter{1};

// ─────────────────────────────────────────────────────────────────────────────
// MarkupElement 矢量操作
// ─────────────────────────────────────────────────────────────────────────────

cv::Rect MarkupElement::getBoundingBox() const {
    if (const auto* handler = MarkupToolRegistry::instance().getHandler(tool)) {
        return handler->getBoundingBox(*this);
    }
    return cv::Rect();
}

HitArea MarkupElement::hitTestEx(cv::Point pt, int padding, float handleScale) const {
    if (const auto* handler = MarkupToolRegistry::instance().getHandler(tool)) {
        const float resolvedScale = (handleScale > 0.0f)
            ? handleScale
            : (dpiScale > 0.0f ? dpiScale : 1.0f);
        return handler->hitTest(*this, pt, padding, resolvedScale);
    }
    return HitArea::None;
}

void MarkupElement::moveBy(int dx, int dy) {
    startPt.x += dx; startPt.y += dy;
    endPt.x += dx; endPt.y += dy;
    for (auto& pt : penPoints) {
        pt.x += dx; pt.y += dy;
    }
    for (auto& rc : textSpans) {
        rc.x += dx; rc.y += dy;
    }
}

void MarkupElement::resize(int dx, int dy, HitArea handle) {
    if (const auto* handler = MarkupToolRegistry::instance().getHandler(tool)) {
        handler->resize(*this, dx, dy, handle);
    }
}

void MarkupElement::resizeFromSnapshot(const MarkupElement& origin, int totalDx, int totalDy, HitArea handle) {
    if (const auto* handler = MarkupToolRegistry::instance().getHandler(tool)) {
        handler->resizeFromSnapshot(origin, *this, totalDx, totalDy, handle);
    }
}

void IMarkupToolHandler::resizeFromSnapshot(const MarkupElement& origin, MarkupElement& element,
                                            int totalDx, int totalDy, HitArea handle) const {
    const uint32_t savedId = element.id;
    const bool savedActive = element.isActive;
    const bool savedEditing = element.isEditing;
    const size_t savedCaret = element.textCaret;
    const size_t savedSelAnchor = element.textSelAnchor;
    const uint32_t savedLastCaretTick = element.textLastCaretTick;

    element = origin;
    element.id = savedId;
    element.isActive = savedActive;
    element.isEditing = savedEditing;
    element.textCaret = savedCaret;
    element.textSelAnchor = savedSelAnchor;
    element.textLastCaretTick = savedLastCaretTick;

    resize(element, totalDx, totalDy, handle);
}

// ─────────────────────────────────────────────────────────────────────────────
// 底图管理
// ─────────────────────────────────────────────────────────────────────────────

int MarkupEngine::currentNumber(NumberFormat format) const noexcept {
    return m_nextNumbers[numberFormatSlot(format)];
}

void MarkupEngine::resetNumber(int start, NumberFormat format) noexcept {
    m_nextNumbers[numberFormatSlot(format)] = (std::max)(1, start);
}

void MarkupEngine::resetAllNumbers() noexcept {
    m_nextNumbers.fill(1);
}

void MarkupEngine::recalculateNextNumbers() noexcept {
    std::array<int, static_cast<size_t>(NumberFormat::COUNT)> maxByFormat{};
    for (const auto& elem : m_elements) {
        if (elem && elem->tool == MarkupTool::Number) {
            const size_t slot = numberFormatSlot(elem->numberFormat);
            maxByFormat[slot] = (std::max)(maxByFormat[slot], elem->numberValue);
        }
    }
    for (size_t i = 0; i < m_nextNumbers.size(); ++i) {
        m_nextNumbers[i] = maxByFormat[i] + 1;
    }
}

bool MarkupEngine::elementEquivalent(const MarkupElement& a, const MarkupElement& b) noexcept {
    if (a.id != b.id ||
        a.tool != b.tool ||
        a.color != b.color ||
        std::abs(a.thickness - b.thickness) > 1e-3f ||
        a.lineStyle != b.lineStyle ||
        a.fill != b.fill ||
        std::abs(a.cornerRadius - b.cornerRadius) > 1e-3f ||
        a.arrowStyle != b.arrowStyle ||
        a.smoothCurve != b.smoothCurve ||
        a.isMultiPoint != b.isMultiPoint ||
        a.hasCustomCaps != b.hasCustomCaps ||
        a.startCap != b.startCap ||
        a.endCap != b.endCap ||
        a.startPt != b.startPt ||
        a.endPt != b.endPt ||
        std::abs(a.rotationDeg - b.rotationDeg) > 1e-2f ||
        a.text != b.text ||
        std::abs(a.fontSize - b.fontSize) > 1e-3f ||
        a.fontFamily != b.fontFamily ||
        a.fontBold != b.fontBold ||
        a.fontItalic != b.fontItalic ||
        a.fontUnderline != b.fontUnderline ||
        a.textAlign != b.textAlign ||
        std::abs(a.textMaxWidth - b.textMaxWidth) > 0.5f ||
        a.hasCustomTextWidth != b.hasCustomTextWidth ||
        std::abs(a.customTextBoxHeight - b.customTextBoxHeight) > 0.5f ||
        a.textOutline != b.textOutline ||
        a.textOutlineColor != b.textOutlineColor ||
        std::abs(a.outlineThickness - b.outlineThickness) > 1e-3f ||
        a.hasCustomOutline != b.hasCustomOutline ||
        a.textBoxBorder != b.textBoxBorder ||
        a.textBoxBorderColor != b.textBoxBorderColor ||
        std::abs(a.textBoxBorderWidth - b.textBoxBorderWidth) > 1e-3f ||
        a.textBoxBorderStyle != b.textBoxBorderStyle ||
        std::abs(a.textBoxCornerRadius - b.textBoxCornerRadius) > 1e-3f ||
        a.textBoxFill != b.textBoxFill ||
        a.textBoxFillColor != b.textBoxFillColor ||
        a.textShadow != b.textShadow ||
        a.isCurvedText != b.isCurvedText ||
        a.curvedTextShowPath != b.curvedTextShowPath ||
        a.curvedTextShowEndDots != b.curvedTextShowEndDots ||
        a.curvedTextPathStyle != b.curvedTextPathStyle ||
        a.numberValue != b.numberValue ||
        std::abs(a.dpiScale - b.dpiScale) > 1e-3f ||
        a.numberShape != b.numberShape ||
        a.numberFormat != b.numberFormat ||
        a.hideNumberLabel != b.hideNumberLabel ||
        a.hasLeaderArrow != b.hasLeaderArrow ||
        a.mosaicBlockSize != b.mosaicBlockSize ||
        std::abs(a.magnifierScale - b.magnifierScale) > 1e-3f ||
        a.magnifierRadius != b.magnifierRadius ||
        a.magnifierRadiusY != b.magnifierRadiusY ||
        a.magnifierCalloutStyle != b.magnifierCalloutStyle ||
        std::abs(a.spotlightDimAlpha - b.spotlightDimAlpha) > 1e-3f ||
        a.spotlightEllipse != b.spotlightEllipse ||
        a.spotlightShowBorder != b.spotlightShowBorder ||
        a.watermarkText != b.watermarkText ||
        std::abs(a.watermarkOpacity - b.watermarkOpacity) > 1e-3f ||
        std::abs(a.watermarkAngle - b.watermarkAngle) > 1e-3f ||
        a.watermarkSpacing != b.watermarkSpacing ||
        a.inpaintRadius != b.inpaintRadius ||
        a.isFreehandMask != b.isFreehandMask ||
        a.penPoints.size() != b.penPoints.size() ||
        a.textSpans.size() != b.textSpans.size()) {
        return false;
    }
    for (size_t i = 0; i < a.penPoints.size(); ++i) {
        if (a.penPoints[i] != b.penPoints[i]) return false;
    }
    for (size_t i = 0; i < a.textSpans.size(); ++i) {
        if (a.textSpans[i] != b.textSpans[i]) return false;
    }
    return true;
}

bool MarkupEngine::elementsEquivalent(const std::vector<MarkupElement>& a,
                                      const std::vector<MarkupElement>& b) noexcept {
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); ++i) {
        if (!elementEquivalent(a[i], b[i])) return false;
    }
    return true;
}

MarkupEngine::MarkupSnapshot MarkupEngine::captureSnapshot() const {
    MarkupSnapshot snap;
    snap.elements.reserve(m_elements.size());
    for (const auto& elem : m_elements) {
        if (!elem) continue;
        MarkupElement copy = *elem;
        copy.isActive = false;
        copy.isEditing = false;
        snap.elements.push_back(std::move(copy));
    }
    snap.nextNumbers = m_nextNumbers;
    return snap;
}

void MarkupEngine::pushUndoSnapshot() {
    MarkupSnapshot cur = captureSnapshot();
    if (!m_undoHistory.empty() &&
        m_undoHistory.back().nextNumbers == cur.nextNumbers &&
        elementsEquivalent(m_undoHistory.back().elements, cur.elements)) {
        m_redoHistory.clear();
        return;
    }
    if (m_undoHistory.size() >= kMaxUndoSteps) {
        m_undoHistory.pop_front();
    }
    m_undoHistory.push_back(std::move(cur));
    m_redoHistory.clear();
}

void MarkupEngine::commitUndoSnapshot(MarkupSnapshot&& beforeState) {
    const MarkupSnapshot cur = captureSnapshot();
    if (beforeState.nextNumbers == cur.nextNumbers &&
        elementsEquivalent(beforeState.elements, cur.elements)) {
        return;
    }
    if (m_undoHistory.size() >= kMaxUndoSteps) {
        m_undoHistory.pop_front();
    }
    m_undoHistory.push_back(std::move(beforeState));
    m_redoHistory.clear();
}

void MarkupEngine::restoreSnapshot(const MarkupSnapshot& snapshot) {
    m_elements.clear();
    m_elements.reserve(snapshot.elements.size());
    uint32_t maxId = 0;
    for (const auto& item : snapshot.elements) {
        auto copy = std::make_unique<MarkupElement>(item);
        copy->isActive = false;
        copy->isEditing = false;
        if (copy->id == 0) {
            copy->id = g_elementIdCounter++;
        }
        maxId = (std::max)(maxId, copy->id);
        m_elements.push_back(std::move(copy));
    }
    uint32_t curCounter = g_elementIdCounter.load(std::memory_order_relaxed);
    while (curCounter <= maxId &&
           !g_elementIdCounter.compare_exchange_weak(curCounter, maxId + 1, std::memory_order_relaxed)) {}

    m_nextNumbers = snapshot.nextNumbers;
    m_underlayCache.release();
    m_underlayElements.clear();
}

std::vector<MarkupElement> MarkupEngine::exportElements() const {
    return captureSnapshot().elements;
}

void MarkupEngine::importElements(const std::vector<MarkupElement>& elems) {
    m_undoHistory.clear();
    m_redoHistory.clear();
    m_elements.clear();
    m_elements.reserve(elems.size());

    uint32_t maxId = 0;
    for (const auto& src : elems) {
        auto copy = std::make_unique<MarkupElement>(src);
        copy->isActive = false;
        copy->isEditing = false;
        if (copy->id == 0) {
            copy->id = g_elementIdCounter++;
        }
        maxId = (std::max)(maxId, copy->id);
        m_elements.push_back(std::move(copy));
    }
    uint32_t curCounter = g_elementIdCounter.load(std::memory_order_relaxed);
    while (curCounter <= maxId &&
           !g_elementIdCounter.compare_exchange_weak(curCounter, maxId + 1, std::memory_order_relaxed)) {}

    recalculateNextNumbers();
    m_underlayCache.release();
    m_underlayElements.clear();
}

void MarkupEngine::setBaseImage(const cv::Mat& image) {
    m_baseImage = image.clone();
    m_elements.clear();
    m_undoHistory.clear();
    m_redoHistory.clear();
    m_filterRoiCache.clear();
    m_underlayCache.release();
    m_underlayElements.clear();
    ++m_baseRevision;
    resetAllNumbers();
    LOG_DEBUG("标注引擎: 设置底图 {}x{}", image.cols, image.rows);
}

void MarkupEngine::updateBaseImage(const cv::Mat& image) {
    // 仅替换底图，保留标注/撤销栈/序号状态（选区二次调整后重裁用）
    m_baseImage = image.clone();
    if (m_baseImage.cols > 0) {
        for (auto& e : m_elements) {
            if (e && e->tool == MarkupTool::Text && !e->hasCustomTextWidth) {
                e->textMaxWidth = CaptureTextEditor::computeAvailableBoxWidth(
                    m_baseImage.cols, e->startPt.x, e->fontSize);
                e->textRenderSize = cv::Size(0, 0);
            }
        }
    }
    m_filterRoiCache.clear();
    m_underlayCache.release();
    m_underlayElements.clear();
    ++m_baseRevision;
}

void MarkupEngine::translateAll(int dx, int dy) {
    if (dx == 0 && dy == 0) return;
    for (auto& e : m_elements) {
        if (e) {
            e->moveBy(dx, dy);
            if (e->tool == MarkupTool::Text && !e->hasCustomTextWidth && m_baseImage.cols > 0) {
                e->textMaxWidth = CaptureTextEditor::computeAvailableBoxWidth(
                    m_baseImage.cols, e->startPt.x, e->fontSize);
                e->textRenderSize = cv::Size(0, 0);
            }
        }
    }
    for (auto& snap : m_undoHistory) {
        for (auto& e : snap.elements) e.moveBy(dx, dy);
    }
    for (auto& snap : m_redoHistory) {
        for (auto& e : snap.elements) e.moveBy(dx, dy);
    }
    m_filterRoiCache.clear();
    m_underlayCache.release();
    m_underlayElements.clear();
}

void MarkupEngine::invalidateFilterAndUnderlayCache() const {
    m_filterRoiCache.clear();
    m_underlayCache.release();
    m_underlayElements.clear();
    m_underlayBaseRev = 0;
}

bool MarkupEngine::hasInpaintElements() const noexcept {
    for (const auto& elem : m_elements) {
        if (elem && elem->tool == MarkupTool::Inpaint) {
            return true;
        }
    }
    return false;
}

cv::Mat MarkupEngine::getCompositeImage(bool includeActiveHandles, bool interactivePreview) const {
    if (m_baseImage.empty()) return {};
    if (m_elements.empty()) return m_baseImage.clone();

    struct PreviewScopeGuard {
        bool& slot;
        bool prev;
        ~PreviewScopeGuard() { slot = prev; }
    } previewGuard{m_interactivePreview, m_interactivePreview};
    m_interactivePreview = interactivePreview;

    auto isStageCForeground = [](MarkupTool t) noexcept {
        return t != MarkupTool::Mosaic &&
               t != MarkupTool::Blur &&
               t != MarkupTool::Inpaint &&
               t != MarkupTool::Spotlight;
    };

    const size_t total = m_elements.size();
    if (total >= 2 && m_elements.back() && isStageCForeground(m_elements.back()->tool)) {
        const size_t prefixCount = total - 1;
        bool cacheHit = (!m_underlayCache.empty() &&
                         m_underlayBaseRev == m_baseRevision &&
                         m_underlayCache.size() == m_baseImage.size() &&
                         m_underlayCache.type() == m_baseImage.type() &&
                         m_underlayElements.size() == prefixCount);
        if (cacheHit) {
            for (size_t i = 0; i < prefixCount; ++i) {
                if (!m_elements[i] || !elementEquivalent(*m_elements[i], m_underlayElements[i])) {
                    cacheHit = false;
                    break;
                }
            }
        }

        if (!cacheHit) {
            cv::Mat prefixCanvas = m_baseImage.clone();
            renderSubset(prefixCanvas, prefixCount, false);
            m_underlayCache = prefixCanvas;
            m_underlayBaseRev = m_baseRevision;
            m_underlayElements.clear();
            m_underlayElements.reserve(prefixCount);
            for (size_t i = 0; i < prefixCount; ++i) {
                if (m_elements[i]) {
                    MarkupElement spec = *m_elements[i];
                    spec.isActive = false;
                    spec.isEditing = false;
                    m_underlayElements.push_back(std::move(spec));
                }
            }
        }

        cv::Mat result = m_underlayCache.clone();
        renderElement(result, *m_elements.back(), false);
        if (includeActiveHandles) {
            for (const auto& elem : m_elements) {
                if (elem && elem->isActive) {
                    if (const auto* handler = MarkupToolRegistry::instance().getHandler(elem->tool)) {
                        handler->renderActiveHandles(result, *elem);
                    }
                }
            }
        }
        return result;
    }

    cv::Mat result = m_baseImage.clone();
    renderAll(result, includeActiveHandles);
    return result;
}

bool MarkupEngine::isElementSpriteDraggable(const MarkupElement& elem) noexcept {
    switch (elem.tool) {
        case MarkupTool::Text:
        case MarkupTool::Rectangle:
        case MarkupTool::Ellipse:
        case MarkupTool::Arrow:
        case MarkupTool::Line:
        case MarkupTool::Pen:
        case MarkupTool::Number:
            return true;
        default:
            return false;
    }
}

cv::Mat MarkupEngine::getCompositeImageExcluding(uint32_t excludeId,
                                                 bool includeActiveHandles,
                                                 bool interactivePreview) const {
    if (m_baseImage.empty()) return {};
    if (m_elements.empty()) return m_baseImage.clone();

    struct PreviewScopeGuard {
        bool& slot;
        bool prev;
        ~PreviewScopeGuard() { slot = prev; }
    } previewGuard{m_interactivePreview, m_interactivePreview};
    m_interactivePreview = interactivePreview;

    cv::Mat result = m_baseImage.clone();
    renderSubset(result, m_elements.size(), includeActiveHandles, excludeId);
    return result;
}

cv::Mat MarkupEngine::renderElementToTransparentPatch(const MarkupElement& elem,
                                                      bool includeActiveHandles,
                                                      cv::Rect& outDocBounds) const {
    outDocBounds = {};
    if (!isElementSpriteDraggable(elem)) return {};
    const auto* handler = MarkupToolRegistry::instance().getHandler(elem.tool);
    if (!handler) return {};

    // 复制并固定在原图尺寸下的换行与自适应描边色，确保局部画布黑/白双底烘焙色彩 100% 一致
    MarkupElement localElem = elem;
    if (localElem.tool == MarkupTool::Text) {
        if (!localElem.hasCustomTextWidth && localElem.textMaxWidth <= 0.0f && !m_baseImage.empty()) {
            localElem.textMaxWidth = CaptureTextEditor::computeAvailableBoxWidth(
                m_baseImage.cols, localElem.startPt.x, localElem.fontSize);
        }
        if (localElem.textOutline && localElem.textOutlineColor.isAuto() && !m_baseImage.empty()) {
            const cv::Rect origBox = handler->getBoundingBox(localElem);
            localElem.textOutlineColor = resolveTextOutlineColor(
                localElem.color, localElem.textOutlineColor, m_baseImage, origBox,
                localElem.fill, localElem.textBoxFill, localElem.textBoxFillColor);
        }
    }

    const cv::Rect rawBox = (localElem.supportsRotation() && transform2d::isRotated(localElem.rotationDeg))
        ? transform2d::computeWorldAabb(handler->getBoundingBox(localElem), localElem.rotationDeg)
        : handler->getBoundingBox(localElem);
    if (rawBox.width <= 0 || rawBox.height <= 0) return {};

    const float dpi = resolveElementDpiScale(localElem.dpiScale);
    const int handleMargin = includeActiveHandles ? static_cast<int>(std::ceil(52.0f * dpi)) : 16;
    const float physStroke = resolvePhysicalStrokeWidth(localElem.thickness, localElem.dpiScale, 1.0f);
    const float physOutline = (std::max)(0.0f, localElem.outlineThickness) * dpi;
    const int strokeMargin = static_cast<int>(std::ceil(physStroke * 4.5f + physOutline * 2.5f + 24.0f * dpi));
    const int pad = (std::max)(handleMargin, strokeMargin);

    const cv::Rect patchBounds(
        rawBox.x - pad,
        rawBox.y - pad,
        rawBox.width + pad * 2,
        rawBox.height + pad * 2);
    if (patchBounds.width <= 0 || patchBounds.height <= 0 ||
        patchBounds.width > 4096 || patchBounds.height > 4096) {
        return {};
    }

    localElem.moveBy(-patchBounds.x, -patchBounds.y);
    // 防止 TextHandler::render 对未锁定宽度的文本框按局部画布宽度重算 textMaxWidth
    if (localElem.tool == MarkupTool::Text && localElem.textMaxWidth > 0.0f) {
        localElem.hasCustomTextWidth = true;
    }

    auto paintOnMatte = [&](const cv::Scalar& matteColor) -> cv::Mat {
        cv::Mat canvas(patchBounds.height, patchBounds.width, CV_8UC3, matteColor);
        if (localElem.color.a > 0 && localElem.color.a < 255) {
            cv::Mat layer = canvas.clone();
            handler->render(layer, localElem);
            const double alpha = std::clamp(static_cast<double>(localElem.color.a) / 255.0, 0.05, 1.0);
            cv::addWeighted(layer, alpha, canvas, 1.0 - alpha, 0.0, canvas);
        } else {
            handler->render(canvas, localElem);
        }
        if (includeActiveHandles && localElem.isActive) {
            handler->renderActiveHandles(canvas, localElem);
        }
        return canvas;
    };

    // 双背景差值反解精确预乘 Alpha：
    // 对任意 Porter-Duff Source-Over 渲染结果，C_black = a * C_src，C_white = a * C_src + (1 - a) * 255
    // => a = 1 - (C_white - C_black) / 255，且预乘通道直接为 C_black（天然适配 D2D1_ALPHA_MODE_PREMULTIPLIED）
    const cv::Mat blackCanvas = paintOnMatte(cv::Scalar(0, 0, 0));
    const cv::Mat whiteCanvas = paintOnMatte(cv::Scalar(255, 255, 255));

    cv::Mat premulBgra(patchBounds.height, patchBounds.width, CV_8UC4);
    for (int y = 0; y < patchBounds.height; ++y) {
        const auto* rowB = blackCanvas.ptr<cv::Vec3b>(y);
        const auto* rowW = whiteCanvas.ptr<cv::Vec3b>(y);
        auto* rowOut = premulBgra.ptr<cv::Vec4b>(y);
        for (int x = 0; x < patchBounds.width; ++x) {
            const int db = static_cast<int>(rowW[x][0]) - static_cast<int>(rowB[x][0]);
            const int dg = static_cast<int>(rowW[x][1]) - static_cast<int>(rowB[x][1]);
            const int dr = static_cast<int>(rowW[x][2]) - static_cast<int>(rowB[x][2]);
            const int aB = std::clamp(255 - db, 0, 255);
            const int aG = std::clamp(255 - dg, 0, 255);
            const int aR = std::clamp(255 - dr, 0, 255);
            const int alpha = (aB + aG + aR + 1) / 3;
            if (alpha <= 0) {
                rowOut[x] = cv::Vec4b(0, 0, 0, 0);
            } else {
                const uint8_t a8 = static_cast<uint8_t>(alpha);
                rowOut[x] = cv::Vec4b(
                    (std::min)(rowB[x][0], a8),
                    (std::min)(rowB[x][1], a8),
                    (std::min)(rowB[x][2], a8),
                    a8);
            }
        }
    }

    outDocBounds = patchBounds;
    return premulBgra;
}

// ─────────────────────────────────────────────────────────────────────────────
// 元素操作
// ─────────────────────────────────────────────────────────────────────────────

MarkupElement* MarkupEngine::addElement(std::unique_ptr<MarkupElement> element) {
    if (!element) return nullptr;
    pushUndoSnapshot();
    if (element->id == 0) {
        element->id = g_elementIdCounter++;
    }
    m_elements.push_back(std::move(element));
    return m_elements.back().get();
}

bool MarkupEngine::undo() {
    if (m_undoHistory.empty()) return false;

    MarkupSnapshot current = captureSnapshot();
    if (m_redoHistory.size() >= kMaxUndoSteps) {
        m_redoHistory.pop_front();
    }
    m_redoHistory.push_back(std::move(current));

    MarkupSnapshot prev = std::move(m_undoHistory.back());
    m_undoHistory.pop_back();
    restoreSnapshot(prev);

    LOG_DEBUG("标注引擎: 撤销, 剩余元素数={}", m_elements.size());
    return true;
}

bool MarkupEngine::redo() {
    if (m_redoHistory.empty()) return false;

    MarkupSnapshot current = captureSnapshot();
    if (m_undoHistory.size() >= kMaxUndoSteps) {
        m_undoHistory.pop_front();
    }
    m_undoHistory.push_back(std::move(current));

    MarkupSnapshot next = std::move(m_redoHistory.back());
    m_redoHistory.pop_back();
    restoreSnapshot(next);

    LOG_DEBUG("标注引擎: 重做, 剩余元素数={}", m_elements.size());
    return true;
}

void MarkupEngine::clearAll() {
    m_elements.clear();
    m_undoHistory.clear();
    m_redoHistory.clear();
    m_filterRoiCache.clear();
    m_underlayCache.release();
    m_underlayElements.clear();
    resetAllNumbers();
}

void MarkupEngine::resetSession() {
    clearAll();
    m_baseImage.release();
    m_underlayCache.release();
    m_filterRoiCache.clear();
    m_elements.shrink_to_fit();
    m_underlayElements.shrink_to_fit();
    ++m_baseRevision;
}

bool MarkupEngine::clearElementsUndoable() {
    if (m_elements.empty()) {
        resetAllNumbers();
        return false;
    }
    pushUndoSnapshot();
    m_elements.clear();
    m_underlayCache.release();
    m_underlayElements.clear();
    resetAllNumbers();
    return true;
}

void MarkupEngine::removeElement(uint32_t id) {
    const auto found = std::find_if(m_elements.begin(), m_elements.end(),
        [id](const std::unique_ptr<MarkupElement>& e) { return e && e->id == id; });
    if (found == m_elements.end()) return;

    pushUndoSnapshot();
    m_elements.erase(std::remove_if(m_elements.begin(), m_elements.end(),
        [id](const std::unique_ptr<MarkupElement>& e) { return !e || e->id == id; }),
        m_elements.end());
    m_filterRoiCache.erase(id);
    m_underlayCache.release();
    m_underlayElements.clear();

    recalculateNextNumbers();
}

HitResult MarkupEngine::getElementAtEx(cv::Point pt, int padding, float handleScale) const {
    // 倒序查找，优先命中上层元素
    for (auto it = m_elements.rbegin(); it != m_elements.rend(); ++it) {
        if (!*it) continue;
        HitArea area = (*it)->hitTestEx(pt, padding, handleScale);
        if (area != HitArea::None) {
            return { it->get(), area };
        }
    }
    return { nullptr, HitArea::None };
}

MarkupElement* MarkupEngine::getElementById(uint32_t id) const {
    for (const auto& elem : m_elements) {
        if (!elem) continue;
        if (elem->id == id) return elem.get();
    }
    return nullptr;
}

// ─────────────────────────────────────────────────────────────────────────────
// 工具快捷方法
// ─────────────────────────────────────────────────────────────────────────────

MarkupElement* MarkupEngine::drawRectangle(cv::Point p1, cv::Point p2, MarkupColor color, float thickness) {
    auto elem = std::make_unique<MarkupElement>();
    elem->tool = MarkupTool::Rectangle;
    elem->startPt = cv::Point((std::min)(p1.x, p2.x), (std::min)(p1.y, p2.y));
    elem->endPt   = cv::Point((std::max)(p1.x, p2.x), (std::max)(p1.y, p2.y));
    elem->color = color;
    elem->thickness = thickness;
    return addElement(std::move(elem));
}

MarkupElement* MarkupEngine::drawLine(cv::Point p1, cv::Point p2, MarkupColor color, float thickness, LineStyle style) {
    auto elem = std::make_unique<MarkupElement>();
    elem->tool = MarkupTool::Line;
    elem->startPt = p1;
    elem->endPt = p2;
    elem->color = color;
    elem->thickness = thickness;
    elem->lineStyle = style;
    return addElement(std::move(elem));
}

MarkupElement* MarkupEngine::drawPolyline(const std::vector<cv::Point>& points, MarkupColor color,
                                          float thickness, LineStyle style, bool smoothCurve) {
    if (points.size() < 2) return nullptr;
    auto elem = std::make_unique<MarkupElement>();
    elem->tool = MarkupTool::Line;
    elem->isMultiPoint = true;
    elem->penPoints = points;
    elem->startPt = points.front();
    elem->endPt = points.back();
    elem->color = color;
    elem->thickness = thickness;
    elem->lineStyle = style;
    elem->smoothCurve = smoothCurve;
    return addElement(std::move(elem));
}

MarkupElement* MarkupEngine::drawArrow(cv::Point from, cv::Point to, MarkupColor color, float thickness) {
    auto elem = std::make_unique<MarkupElement>();
    elem->tool = MarkupTool::Arrow;
    elem->startPt = from;
    elem->endPt = to;
    elem->color = color;
    elem->thickness = thickness;
    return addElement(std::move(elem));
}

MarkupElement* MarkupEngine::drawEllipse(cv::Point p1, cv::Point p2, MarkupColor color, float thickness) {
    auto elem = std::make_unique<MarkupElement>();
    elem->tool = MarkupTool::Ellipse;
    elem->startPt = cv::Point((std::min)(p1.x, p2.x), (std::min)(p1.y, p2.y));
    elem->endPt   = cv::Point((std::max)(p1.x, p2.x), (std::max)(p1.y, p2.y));
    elem->color = color;
    elem->thickness = thickness;
    return addElement(std::move(elem));
}

MarkupElement* MarkupEngine::drawPenStroke(const std::vector<cv::Point>& points, MarkupColor color, float thickness) {
    if (points.size() < 2) return nullptr;
    auto elem = std::make_unique<MarkupElement>();
    elem->tool = MarkupTool::Pen;
    if (points.size() >= 3) {
        elem->penPoints = generateSmoothSpline(points, 8);
    } else {
        elem->penPoints = points;
    }
    elem->color = color;
    elem->thickness = thickness;
    return addElement(std::move(elem));
}

MarkupElement* MarkupEngine::drawHighlight(cv::Point p1, cv::Point p2, MarkupColor color) {
    auto elem = std::make_unique<MarkupElement>();
    elem->tool = MarkupTool::Highlight;
    elem->startPt = cv::Point((std::min)(p1.x, p2.x), (std::min)(p1.y, p2.y));
    elem->endPt   = cv::Point((std::max)(p1.x, p2.x), (std::max)(p1.y, p2.y));
    elem->color = color;
    elem->color.a = 210;  // 正片叠底荧光笔默认高鲜明度
    return addElement(std::move(elem));
}

MarkupElement* MarkupEngine::drawFreehandHighlight(const std::vector<cv::Point>& points, MarkupColor color, float thickness) {
    if (points.empty()) return nullptr;
    auto elem = std::make_unique<MarkupElement>();
    elem->tool = MarkupTool::Highlight;
    if (points.size() >= 3) {
        elem->penPoints = generateSmoothSpline(points, 6);
    } else {
        elem->penPoints = points;
    }
    int minX = elem->penPoints.front().x, minY = elem->penPoints.front().y;
    int maxX = minX, maxY = minY;
    for (const auto& pt : elem->penPoints) {
        minX = (std::min)(minX, pt.x);
        minY = (std::min)(minY, pt.y);
        maxX = (std::max)(maxX, pt.x);
        maxY = (std::max)(maxY, pt.y);
    }
    elem->startPt = cv::Point(minX, minY);
    elem->endPt = cv::Point(maxX, maxY);
    elem->color = color;
    elem->color.a = 215;
    elem->thickness = (std::max)(10.0f, thickness);
    return addElement(std::move(elem));
}

MarkupElement* MarkupEngine::drawTextHighlightSpans(const std::vector<cv::Rect>& spans, MarkupColor color) {
    std::vector<cv::Rect> valid;
    valid.reserve(spans.size());
    int minX = INT_MAX, minY = INT_MAX, maxX = INT_MIN, maxY = INT_MIN;
    for (const auto& r : spans) {
        if (r.width <= 0 || r.height <= 0) continue;
        valid.push_back(r);
        minX = (std::min)(minX, r.x);
        minY = (std::min)(minY, r.y);
        maxX = (std::max)(maxX, r.x + r.width);
        maxY = (std::max)(maxY, r.y + r.height);
    }
    if (valid.empty()) return nullptr;

    auto elem = std::make_unique<MarkupElement>();
    elem->tool = MarkupTool::Highlight;
    elem->textSpans = std::move(valid);
    elem->startPt = cv::Point(minX, minY);
    elem->endPt = cv::Point(maxX, maxY);
    elem->color = color;
    elem->color.a = 220;
    return addElement(std::move(elem));
}

MarkupElement* MarkupEngine::drawTextUnderlineSpans(const std::vector<cv::Rect>& spans, MarkupColor color,
                                                    LineStyle style, float thickness) {
    std::vector<cv::Rect> valid;
    valid.reserve(spans.size());
    int minX = INT_MAX, minY = INT_MAX, maxX = INT_MIN, maxY = INT_MIN;
    int sumH = 0;
    for (const auto& r : spans) {
        if (r.width <= 0 || r.height <= 0) continue;
        valid.push_back(r);
        minX = (std::min)(minX, r.x);
        minY = (std::min)(minY, r.y);
        maxX = (std::max)(maxX, r.x + r.width);
        maxY = (std::max)(maxY, r.y + r.height + 5);
        sumH += r.height;
    }
    if (valid.empty()) return nullptr;

    const float avgH = static_cast<float>(sumH) / static_cast<float>(valid.size());
    auto elem = std::make_unique<MarkupElement>();
    elem->tool = MarkupTool::Line;
    elem->textSpans = std::move(valid);
    elem->startPt = cv::Point(minX, minY);
    elem->endPt = cv::Point(maxX, maxY);
    elem->color = color;
    elem->color.a = 255;
    elem->lineStyle = style;
    elem->thickness = (thickness > 0.5f)
        ? thickness
        : std::clamp(avgH * 0.095f, 1.8f, 2.85f);
    return addElement(std::move(elem));
}

MarkupElement* MarkupEngine::applyMosaic(cv::Point p1, cv::Point p2, int blockSize) {
    blockSize = (std::max)(2, blockSize);
    auto elem = std::make_unique<MarkupElement>();
    elem->tool = MarkupTool::Mosaic;
    elem->startPt = cv::Point((std::min)(p1.x, p2.x), (std::min)(p1.y, p2.y));
    elem->endPt   = cv::Point((std::max)(p1.x, p2.x), (std::max)(p1.y, p2.y));
    elem->mosaicBlockSize = blockSize;
    elem->thickness = static_cast<float>((std::max)(1, blockSize / 2));
    return addElement(std::move(elem));
}

namespace {
void syncFreehandBounds(MarkupElement& elem) {
    if (elem.penPoints.empty()) return;
    int minX = elem.penPoints.front().x;
    int minY = elem.penPoints.front().y;
    int maxX = minX;
    int maxY = minY;
    for (const auto& p : elem.penPoints) {
        if (p.x < minX) minX = p.x;
        if (p.y < minY) minY = p.y;
        if (p.x > maxX) maxX = p.x;
        if (p.y > maxY) maxY = p.y;
    }
    const int halfR = static_cast<int>(std::ceil(std::clamp(elem.thickness, 2.0f, 96.0f) * 0.5f)) + 2;
    elem.startPt = cv::Point(minX - halfR, minY - halfR);
    elem.endPt   = cv::Point(maxX + halfR, maxY + halfR);
}

uint64_t hashPointVector(const std::vector<cv::Point>& pts) noexcept {
    uint64_t h = 14695981039346656037ULL;
    for (const auto& p : pts) {
        const uint64_t packed = (static_cast<uint64_t>(static_cast<uint32_t>(p.x)) << 32) |
                                static_cast<uint64_t>(static_cast<uint32_t>(p.y));
        h ^= packed;
        h *= 1099511628211ULL;
    }
    return h;
}

float pointToSegmentDistSq(cv::Point2f p, cv::Point2f a, cv::Point2f b) noexcept {
    const float dx = b.x - a.x;
    const float dy = b.y - a.y;
    const float lenSq = dx * dx + dy * dy;
    if (lenSq <= 1e-6f) {
        const float ex = p.x - a.x;
        const float ey = p.y - a.y;
        return ex * ex + ey * ey;
    }
    const float t = std::clamp(((p.x - a.x) * dx + (p.y - a.y) * dy) / lenSq, 0.0f, 1.0f);
    const float px = a.x + t * dx;
    const float py = a.y + t * dy;
    const float ex = p.x - px;
    const float ey = p.y - py;
    return ex * ex + ey * ey;
}

float pointToRectDistSq(cv::Point2f p, const cv::Rect& rc) noexcept {
    const float l = static_cast<float>(rc.x);
    const float t = static_cast<float>(rc.y);
    const float r = static_cast<float>(rc.x + rc.width);
    const float b = static_cast<float>(rc.y + rc.height);
    const float cx = std::clamp(p.x, l, r);
    const float cy = std::clamp(p.y, t, b);
    const float dx = p.x - cx;
    const float dy = p.y - cy;
    return dx * dx + dy * dy;
}

float pointToRectBorderDistSq(cv::Point2f p, const cv::Rect& rc) noexcept {
    const float l = static_cast<float>(rc.x);
    const float t = static_cast<float>(rc.y);
    const float r = static_cast<float>(rc.x + rc.width);
    const float b = static_cast<float>(rc.y + rc.height);
    const cv::Point2f tl(l, t), tr(r, t), br(r, b), bl(l, b);
    return (std::min)({
        pointToSegmentDistSq(p, tl, tr),
        pointToSegmentDistSq(p, tr, br),
        pointToSegmentDistSq(p, br, bl),
        pointToSegmentDistSq(p, bl, tl)
    });
}

float pointToEllipseDistSq(cv::Point2f localPt, float cx, float cy, float rx, float ry, bool filled) noexcept {
    if (rx <= 0.5f || ry <= 0.5f) {
        const float dx = localPt.x - cx;
        const float dy = localPt.y - cy;
        return dx * dx + dy * dy;
    }
    if (filled) {
        const float nx = (localPt.x - cx) / rx;
        const float ny = (localPt.y - cy) / ry;
        if (nx * nx + ny * ny <= 1.0f) {
            return 0.0f;
        }
    }
    constexpr int kSegments = 48;
    constexpr float kStep = 2.0f * 3.14159265358979323846f / static_cast<float>(kSegments);
    float minDistSq = std::numeric_limits<float>::max();
    cv::Point2f prev(cx + rx, cy);
    for (int i = 1; i <= kSegments; ++i) {
        const float a = static_cast<float>(i) * kStep;
        const cv::Point2f cur(cx + rx * std::cos(a), cy + ry * std::sin(a));
        const float dSq = pointToSegmentDistSq(localPt, prev, cur);
        if (dSq < minDistSq) {
            minDistSq = dSq;
        }
        prev = cur;
    }
    return minDistSq;
}

bool doesEraserCircleHitObjectElement(const MarkupElement& elem, cv::Point2f pt, float radius) {
    if (elem.tool == MarkupTool::Eraser) {
        return false;
    }
    const auto* handler = MarkupToolRegistry::instance().getHandler(elem.tool);
    if (!handler) {
        return false;
    }

    const float safeR = (std::max)(radius, 0.5f);
    const cv::Point ptInt(static_cast<int>(std::lround(pt.x)), static_cast<int>(std::lround(pt.y)));
    const int padInt = (std::max)(1, static_cast<int>(std::ceil(safeR)));

    auto toLocalIfRotated = [&](const cv::Rect& localBox) -> cv::Point2f {
        if (elem.supportsRotation() && transform2d::isRotated(elem.rotationDeg)) {
            return transform2d::worldToLocal(pt, transform2d::rectCenter(localBox), elem.rotationDeg);
        }
        return pt;
    };

    switch (elem.tool) {
        case MarkupTool::Rectangle: {
            const cv::Rect bbox = handler->getBoundingBox(elem);
            if (bbox.width <= 0 && bbox.height <= 0) return false;
            const cv::Point2f localPt = toLocalIfRotated(bbox);
            const float borderW = (elem.fill && elem.hasCustomOutline) ? elem.outlineThickness : elem.thickness;
            const float hitTol = safeR + (std::max)(borderW * 0.5f, 0.5f);
            const float distSq = elem.fill
                ? pointToRectDistSq(localPt, bbox)
                : pointToRectBorderDistSq(localPt, bbox);
            return distSq <= hitTol * hitTol;
        }

        case MarkupTool::Ellipse: {
            const cv::Rect bbox = handler->getBoundingBox(elem);
            if (bbox.width <= 0 || bbox.height <= 0) return false;
            const float rx = static_cast<float>(bbox.width) * 0.5f;
            const float ry = static_cast<float>(bbox.height) * 0.5f;
            const float cx = static_cast<float>(bbox.x) + rx;
            const float cy = static_cast<float>(bbox.y) + ry;
            const cv::Point2f localPt = toLocalIfRotated(bbox);
            const float borderW = (elem.fill && elem.hasCustomOutline) ? elem.outlineThickness : elem.thickness;
            const float hitTol = safeR + (std::max)(borderW * 0.5f, 0.5f);
            return pointToEllipseDistSq(localPt, cx, cy, rx, ry, elem.fill) <= hitTol * hitTol;
        }

        case MarkupTool::Line: {
            if (!elem.textSpans.empty()) {
                const float hitTol = safeR + (std::max)(elem.thickness * 0.5f, 0.5f) + 2.0f;
                const float hitTolSq = hitTol * hitTol;
                for (const auto& sp : elem.textSpans) {
                    if (sp.width <= 0 || sp.height <= 0) continue;
                    const cv::Rect band(sp.x, sp.y + sp.height / 2, sp.width, (std::max)(4, sp.height / 2 + 4));
                    if (pointToRectDistSq(pt, band) <= hitTolSq) {
                        return true;
                    }
                }
                return false;
            }
            const float hitTol = safeR + (std::max)(elem.thickness * 0.5f, 0.5f);
            if (!elem.isMultiPoint && !elem.smoothCurve && elem.penPoints.size() < 3) {
                const cv::Point2f a(static_cast<float>(elem.startPt.x), static_cast<float>(elem.startPt.y));
                const cv::Point2f b(static_cast<float>(elem.endPt.x), static_cast<float>(elem.endPt.y));
                return pointToSegmentDistSq(pt, a, b) <= hitTol * hitTol;
            }
            if (!elem.smoothCurve && elem.penPoints.size() >= 2) {
                const float hitTolSq = hitTol * hitTol;
                for (size_t i = 1; i < elem.penPoints.size(); ++i) {
                    const cv::Point2f a(static_cast<float>(elem.penPoints[i - 1].x), static_cast<float>(elem.penPoints[i - 1].y));
                    const cv::Point2f b(static_cast<float>(elem.penPoints[i].x), static_cast<float>(elem.penPoints[i].y));
                    if (pointToSegmentDistSq(pt, a, b) <= hitTolSq) {
                        return true;
                    }
                }
                return false;
            }
            const cv::Rect bbox = handler->getBoundingBox(elem);
            const float coarseTol = hitTol + 16.0f;
            if (pointToRectDistSq(pt, bbox) > coarseTol * coarseTol) {
                return false;
            }
            MarkupElement probe = elem;
            probe.isActive = false;
            probe.isEditing = false;
            return handler->hitTest(probe, ptInt, padInt) != HitArea::None;
        }

        case MarkupTool::Arrow: {
            const bool isCurvedArrow =
                (elem.arrowStyle == ArrowStyle::SweepFade ||
                 elem.arrowStyle == ArrowStyle::CubicRibbon ||
                 isTaperedArrowStyle(elem.arrowStyle) ||
                 elem.smoothCurve ||
                 elem.penPoints.size() >= 3);
            const float physThick = resolvePhysicalStrokeWidth(elem.thickness, elem.dpiScale, 1.0f);
            const float hitTol = safeR + (std::max)(physThick * 0.5f, 0.5f);
            if (!isCurvedArrow) {
                const cv::Point2f a(static_cast<float>(elem.startPt.x), static_cast<float>(elem.startPt.y));
                const cv::Point2f b(static_cast<float>(elem.endPt.x), static_cast<float>(elem.endPt.y));
                return pointToSegmentDistSq(pt, a, b) <= hitTol * hitTol;
            }
            const cv::Rect bbox = handler->getBoundingBox(elem);
            const float coarseTol = hitTol + 24.0f;
            if (pointToRectDistSq(pt, bbox) > coarseTol * coarseTol) {
                return false;
            }
            MarkupElement probe = elem;
            probe.isActive = false;
            probe.isEditing = false;
            return handler->hitTest(probe, ptInt, padInt) != HitArea::None;
        }

        case MarkupTool::Text: {
            if (elem.isCurvedText) {
                const cv::Rect bbox = handler->getBoundingBox(elem);
                const float coarseTol = safeR + (std::max)(16.0f, elem.fontSize) + 24.0f;
                if (pointToRectDistSq(pt, bbox) > coarseTol * coarseTol) {
                    return false;
                }
                MarkupElement probe = elem;
                probe.isActive = false;
                probe.isEditing = false;
                return handler->hitTest(probe, ptInt, padInt) != HitArea::None;
            }
            const cv::Rect bbox = handler->getBoundingBox(elem);
            if (bbox.width <= 0 || bbox.height <= 0) return false;
            const cv::Point2f localPt = toLocalIfRotated(bbox);
            return pointToRectDistSq(localPt, bbox) <= safeR * safeR;
        }

        case MarkupTool::Number: {
            const cv::Rect bbox = handler->getBoundingBox(elem);
            const float coarseTol = safeR + 16.0f;
            if (pointToRectDistSq(pt, bbox) > coarseTol * coarseTol) {
                return false;
            }
            MarkupElement probe = elem;
            probe.isActive = false;
            probe.isEditing = false;
            return handler->hitTest(probe, ptInt, padInt) != HitArea::None;
        }

        case MarkupTool::Magnifier: {
            const bool unsetEnd = !elem.hasLeaderArrow &&
                                  elem.endPt.x == 0 && elem.endPt.y == 0 &&
                                  (elem.startPt.x != 0 || elem.startPt.y != 0);
            const cv::Point lc = unsetEnd ? elem.startPt : elem.endPt;
            const int rx = elem.effectiveMagnifierRx();
            const int ry = elem.effectiveMagnifierRy();
            if (elem.numberShape == NumberBadgeShape::RoundedSquare) {
                const cv::Rect lensRc(lc.x - rx, lc.y - ry, rx * 2, ry * 2);
                if (pointToRectDistSq(pt, lensRc) <= safeR * safeR) {
                    return true;
                }
            } else {
                if (pointToEllipseDistSq(pt, static_cast<float>(lc.x), static_cast<float>(lc.y),
                                         static_cast<float>(rx), static_cast<float>(ry), true) <= safeR * safeR) {
                    return true;
                }
            }
            const cv::Point2f srcPt(static_cast<float>(elem.startPt.x), static_cast<float>(elem.startPt.y));
            const cv::Point2f dstPt(static_cast<float>(lc.x), static_cast<float>(lc.y));
            if (std::hypot(dstPt.x - srcPt.x, dstPt.y - srcPt.y) > 8.0f) {
                const float srcHit = safeR + 10.0f;
                if (std::hypot(pt.x - srcPt.x, pt.y - srcPt.y) <= srcHit) {
                    return true;
                }
                const float leaderHit = safeR + 2.0f;
                if (pointToSegmentDistSq(pt, srcPt, dstPt) <= leaderHit * leaderHit) {
                    return true;
                }
            }
            return false;
        }

        case MarkupTool::Spotlight: {
            const cv::Rect bbox = handler->getBoundingBox(elem);
            if (bbox.width <= 0 || bbox.height <= 0) return false;
            const cv::Point2f localPt = toLocalIfRotated(bbox);
            if (elem.spotlightEllipse) {
                const float rx = static_cast<float>(bbox.width) * 0.5f;
                const float ry = static_cast<float>(bbox.height) * 0.5f;
                return pointToEllipseDistSq(localPt,
                                            static_cast<float>(bbox.x) + rx,
                                            static_cast<float>(bbox.y) + ry,
                                            rx, ry, true) <= safeR * safeR;
            }
            return pointToRectDistSq(localPt, bbox) <= safeR * safeR;
        }

        case MarkupTool::Highlight: {
            if (!elem.textSpans.empty()) {
                const float safeRSq = safeR * safeR;
                for (const auto& sp : elem.textSpans) {
                    if (sp.width <= 0 || sp.height <= 0) continue;
                    if (pointToRectDistSq(pt, sp) <= safeRSq) {
                        return true;
                    }
                }
                return false;
            }
            const cv::Rect bbox = handler->getBoundingBox(elem);
            if (bbox.width <= 0 || bbox.height <= 0) return false;
            const cv::Point2f localPt = toLocalIfRotated(bbox);
            return pointToRectDistSq(localPt, bbox) <= safeR * safeR;
        }

        case MarkupTool::Watermark:
        case MarkupTool::Mosaic:
        case MarkupTool::Blur:
        case MarkupTool::Inpaint:
        case MarkupTool::TextReplace: {
            const cv::Rect bbox = handler->getBoundingBox(elem);
            if (bbox.width <= 0 || bbox.height <= 0) return false;
            const cv::Point2f localPt = toLocalIfRotated(bbox);
            return pointToRectDistSq(localPt, bbox) <= safeR * safeR;
        }

        default:
            return false;
    }
}
} // namespace

MarkupElement* MarkupEngine::applyFreehandMosaic(const std::vector<cv::Point>& points,
                                                 float brushWidth,
                                                 int blockSize) {
    if (points.empty()) return nullptr;
    blockSize = (std::max)(2, blockSize);
    auto elem = std::make_unique<MarkupElement>();
    elem->tool = MarkupTool::Mosaic;
    elem->isFreehandMask = true;
    elem->penPoints = points;
    elem->thickness = std::clamp(brushWidth, 4.0f, 96.0f);
    elem->mosaicBlockSize = blockSize;
    syncFreehandBounds(*elem);
    return addElement(std::move(elem));
}

MarkupElement* MarkupEngine::applyBlur(cv::Point p1, cv::Point p2, int kernelSize) {
    auto elem = std::make_unique<MarkupElement>();
    elem->tool = MarkupTool::Blur;
    elem->startPt = cv::Point((std::min)(p1.x, p2.x), (std::min)(p1.y, p2.y));
    elem->endPt   = cv::Point((std::max)(p1.x, p2.x), (std::max)(p1.y, p2.y));
    elem->mosaicBlockSize = kernelSize;
    elem->thickness = static_cast<float>((std::max)(1, kernelSize / 3));
    return addElement(std::move(elem));
}

MarkupElement* MarkupEngine::applyFreehandBlur(const std::vector<cv::Point>& points,
                                               float brushWidth,
                                               int kernelSize) {
    if (points.empty()) return nullptr;
    auto elem = std::make_unique<MarkupElement>();
    elem->tool = MarkupTool::Blur;
    elem->isFreehandMask = true;
    elem->penPoints = points;
    elem->thickness = std::clamp(brushWidth, 4.0f, 96.0f);
    elem->mosaicBlockSize = (std::max)(3, kernelSize);
    syncFreehandBounds(*elem);
    return addElement(std::move(elem));
}

MarkupElement* MarkupEngine::addText(cv::Point position, const std::string& text, MarkupColor color, float fontSize,
                                     bool textOutline, MarkupColor outlineColor) {
    auto elem = std::make_unique<MarkupElement>();
    elem->tool = MarkupTool::Text;
    elem->startPt = position;
    elem->endPt = position;
    elem->text = text;
    elem->color = color;
    elem->fontSize = fontSize;
    if (m_baseImage.cols > 0) {
        elem->textMaxWidth = CaptureTextEditor::computeAvailableBoxWidth(
            m_baseImage.cols, position.x, fontSize);
    }
    elem->textOutline = textOutline;
    elem->textOutlineColor = outlineColor;
    return addElement(std::move(elem));
}

MarkupElement* MarkupEngine::drawNumberMark(cv::Point position, MarkupColor color, float dpiScale,
                                            NumberBadgeShape shape, NumberFormat format, bool hideLabel) {
    const size_t slot = numberFormatSlot(format);
    const int assigned = m_nextNumbers[slot];
    auto elem = std::make_unique<MarkupElement>();
    elem->tool = MarkupTool::Number;
    elem->startPt = position;
    elem->endPt = position;
    elem->color = color;
    elem->numberValue = assigned;
    elem->dpiScale = dpiScale;
    elem->numberShape = shape;
    elem->numberFormat = format;
    elem->hideNumberLabel = hideLabel;
    MarkupElement* added = addElement(std::move(elem));
    if (added) {
        m_nextNumbers[slot] = assigned + 1;
    }
    return added;
}

int MarkupEngine::addNumberMark(cv::Point position, MarkupColor color, float dpiScale,
                                NumberBadgeShape shape, NumberFormat format, bool hideLabel) {
    auto* elem = drawNumberMark(position, color, dpiScale, shape, format, hideLabel);
    return elem ? elem->numberValue : 0;
}

MarkupElement* MarkupEngine::addMagnifier(cv::Point center, float scale, int radius) {
    auto elem = std::make_unique<MarkupElement>();
    elem->tool = MarkupTool::Magnifier;
    elem->startPt = center;
    elem->endPt = center;
    elem->color = MarkupColor::White();
    elem->thickness = 3.0f;
    elem->fill = true; // 默认展示精致倍率微晶胶囊，可通过填充开关切换显隐
    elem->magnifierScale = std::clamp(scale, 1.1f, 8.0f);
    elem->magnifierRadius = std::clamp(radius, 20, 500);
    elem->magnifierRadiusY = elem->magnifierRadius;
    return addElement(std::move(elem));
}

MarkupElement* MarkupEngine::addSpotlight(cv::Point p1, cv::Point p2, MarkupColor color, float dimAlpha, bool ellipse) {
    auto elem = std::make_unique<MarkupElement>();
    elem->tool = MarkupTool::Spotlight;
    elem->startPt = cv::Point((std::min)(p1.x, p2.x), (std::min)(p1.y, p2.y));
    elem->endPt   = cv::Point((std::max)(p1.x, p2.x), (std::max)(p1.y, p2.y));
    elem->color = color;
    elem->spotlightDimAlpha = dimAlpha;
    elem->spotlightEllipse = ellipse;
    LOG_DEBUG("标注引擎: 添加聚光灯 ({},{})→({},{}) dimAlpha={:.2f} ellipse={}",
              p1.x, p1.y, p2.x, p2.y, dimAlpha, ellipse);
    return addElement(std::move(elem));
}

MarkupElement* MarkupEngine::addWatermark(cv::Point p1, cv::Point p2, const std::string& text, float opacity, float angle) {
    auto elem = std::make_unique<MarkupElement>();
    elem->tool = MarkupTool::Watermark;
    elem->startPt = cv::Point((std::min)(p1.x, p2.x), (std::min)(p1.y, p2.y));
    elem->endPt   = cv::Point((std::max)(p1.x, p2.x), (std::max)(p1.y, p2.y));
    elem->watermarkText = text;
    elem->watermarkOpacity = opacity;
    elem->watermarkAngle = angle;
    LOG_DEBUG("标注引擎: 添加水印 ({},{})→({},{}) text='{}' opacity={:.2f} angle={:.1f}",
              p1.x, p1.y, p2.x, p2.y, text, opacity, angle);
    return addElement(std::move(elem));
}

MarkupElement* MarkupEngine::applyInpaint(cv::Point p1, cv::Point p2, int radius) {
    radius = std::clamp(radius, 1, 32);
    auto elem = std::make_unique<MarkupElement>();
    elem->tool = MarkupTool::Inpaint;
    elem->startPt = cv::Point((std::min)(p1.x, p2.x), (std::min)(p1.y, p2.y));
    elem->endPt   = cv::Point((std::max)(p1.x, p2.x), (std::max)(p1.y, p2.y));
    elem->inpaintRadius = radius;
    elem->thickness = static_cast<float>(radius);
    LOG_DEBUG("标注引擎: 添加智能消除 ({},{})→({},{}) radius={}",
              p1.x, p1.y, p2.x, p2.y, radius);
    return addElement(std::move(elem));
}

MarkupElement* MarkupEngine::applyFreehandInpaint(const std::vector<cv::Point>& points,
                                                  float brushWidth,
                                                  int radius) {
    if (points.empty()) return nullptr;
    radius = std::clamp(radius, 1, 32);
    auto elem = std::make_unique<MarkupElement>();
    elem->tool = MarkupTool::Inpaint;
    elem->isFreehandMask = true;
    elem->penPoints = points;
    elem->thickness = std::clamp(brushWidth, 4.0f, 96.0f);
    elem->inpaintRadius = radius;
    syncFreehandBounds(*elem);
    LOG_DEBUG("MarkupEngine: added freehand inpaint points={}, brushWidth={:.1f}, radius={}",
              points.size(), elem->thickness, radius);
    return addElement(std::move(elem));
}

bool MarkupEngine::eraseAtPoint(cv::Point2f pt, float radius, bool recordUndo) {
    if (radius <= 0.5f || m_elements.empty()) {
        return false;
    }

    auto isErasableFreehand = [](const MarkupElement& e) noexcept -> bool {
        if (e.penPoints.empty()) return false;
        if (e.tool == MarkupTool::Pen) return true;
        if (e.tool == MarkupTool::Highlight) return true;
        if (e.isFreehandMask &&
            (e.tool == MarkupTool::Mosaic ||
             e.tool == MarkupTool::Blur ||
             e.tool == MarkupTool::Inpaint)) {
            return true;
        }
        return false;
    };

    // 阶段 1（强异常安全只读探测）：绝不提前 std::move(m_elements[i])，
    // 仅收集发生实质擦除/劈断的索引与替换分片。若全程未命中任何图元，
    // m_elements 保持 100% 原样且零堆分配、零快照拷贝，根治提前 return 留空壳 nullptr 崩溃。
    struct EraseReplacement {
        size_t index = 0;
        std::vector<std::unique_ptr<MarkupElement>> pieces;
    };
    std::vector<EraseReplacement> replacements;

    for (size_t idx = 0; idx < m_elements.size(); ++idx) {
        const auto& elemPtr = m_elements[idx];
        if (!elemPtr) continue;
        const MarkupElement& src = *elemPtr;
        if (!isErasableFreehand(src)) {
            if (doesEraserCircleHitObjectElement(src, pt, radius)) {
                replacements.push_back({idx, {}});
            }
            continue;
        }

        const float effRadius = radius + (std::min)(src.thickness * 0.25f, 3.0f);
        const float effRadiusSq = effRadius * effRadius;

        // 1. AABB 快速排斥
        int minX = src.penPoints.front().x;
        int minY = src.penPoints.front().y;
        int maxX = minX;
        int maxY = minY;
        for (const auto& p : src.penPoints) {
            if (p.x < minX) minX = p.x;
            if (p.y < minY) minY = p.y;
            if (p.x > maxX) maxX = p.x;
            if (p.y > maxY) maxY = p.y;
        }
        const float margin = effRadius + 4.0f;
        if (pt.x < static_cast<float>(minX) - margin ||
            pt.x > static_cast<float>(maxX) + margin ||
            pt.y < static_cast<float>(minY) - margin ||
            pt.y > static_cast<float>(maxY) + margin) {
            continue;
        }

        // 2. 单点路径快速判定
        if (src.penPoints.size() == 1) {
            const float dx = static_cast<float>(src.penPoints[0].x) - pt.x;
            const float dy = static_cast<float>(src.penPoints[0].y) - pt.y;
            if (dx * dx + dy * dy <= effRadiusSq) {
                // 擦除整点：替换为空分片集合
                replacements.push_back({idx, {}});
            }
            continue;
        }

        // 3. 局部细分：仅对靠近橡皮擦圆的长线段按 <= 2.5px 步长插值，防止跨段跳跃漏擦
        std::vector<cv::Point> densified;
        densified.reserve(src.penPoints.size() + 16);
        bool anySegmentNear = false;
        const float nearThreshSq = (effRadius + 3.0f) * (effRadius + 3.0f);
        densified.push_back(src.penPoints.front());
        for (size_t i = 1; i < src.penPoints.size(); ++i) {
            const cv::Point a = src.penPoints[i - 1];
            const cv::Point b = src.penPoints[i];
            const cv::Point2f af(static_cast<float>(a.x), static_cast<float>(a.y));
            const cv::Point2f bf(static_cast<float>(b.x), static_cast<float>(b.y));
            const float segDistSq = pointToSegmentDistSq(pt, af, bf);
            if (segDistSq <= nearThreshSq) {
                anySegmentNear = true;
                const float segLen = std::hypot(bf.x - af.x, bf.y - af.y);
                const int steps = static_cast<int>(std::ceil(segLen / 2.5f));
                if (steps > 1) {
                    for (int s = 1; s < steps; ++s) {
                        const float t = static_cast<float>(s) / static_cast<float>(steps);
                        const cv::Point mid(
                            static_cast<int>(std::lround(af.x + (bf.x - af.x) * t)),
                            static_cast<int>(std::lround(af.y + (bf.y - af.y) * t)));
                        if (mid != densified.back()) {
                            densified.push_back(mid);
                        }
                    }
                }
            }
            if (b != densified.back()) {
                densified.push_back(b);
            }
        }

        if (!anySegmentNear) {
            continue;
        }

        // 4. 逐点过滤并在断裂处拆分为独立子路径
        bool erasedAnyPoint = false;
        std::vector<std::vector<cv::Point>> segments;
        std::vector<cv::Point> currentSeg;
        for (const auto& p : densified) {
            const float dx = static_cast<float>(p.x) - pt.x;
            const float dy = static_cast<float>(p.y) - pt.y;
            if (dx * dx + dy * dy <= effRadiusSq) {
                erasedAnyPoint = true;
                if (currentSeg.size() >= 2) {
                    segments.push_back(std::move(currentSeg));
                }
                currentSeg.clear();
            } else {
                currentSeg.push_back(p);
            }
        }
        if (currentSeg.size() >= 2) {
            segments.push_back(std::move(currentSeg));
        }

        if (!erasedAnyPoint) {
            continue;
        }

        EraseReplacement rep;
        rep.index = idx;
        rep.pieces.reserve(segments.size());
        bool reusedOriginalId = false;
        for (auto& seg : segments) {
            auto piece = std::make_unique<MarkupElement>(src);
            piece->isActive = false;
            piece->isEditing = false;
            piece->penPoints = std::move(seg);
            if (reusedOriginalId) {
                piece->id = g_elementIdCounter++;
            } else {
                reusedOriginalId = true;
            }
            if (piece->isFreehandMask) {
                syncFreehandBounds(*piece);
            } else {
                piece->startPt = piece->penPoints.front();
                piece->endPt = piece->penPoints.back();
            }
            rep.pieces.push_back(std::move(piece));
        }
        replacements.push_back(std::move(rep));
    }

    if (replacements.empty()) {
        return false;
    }

    // 阶段 2（原子提交）：先在 m_elements 仍 100% 完整时捕获事前快照，
    // 再预留完整容量并按原顺序无损归并，杜绝任何 nullptr 残留在 m_elements 中。
    MarkupSnapshot beforeSnap;
    if (recordUndo) {
        beforeSnap = captureSnapshot();
    }

    size_t finalSize = m_elements.size();
    for (const auto& rep : replacements) {
        finalSize = finalSize - 1 + rep.pieces.size();
    }

    std::vector<std::unique_ptr<MarkupElement>> rebuilt;
    rebuilt.reserve(finalSize);

    size_t repCursor = 0;
    for (size_t idx = 0; idx < m_elements.size(); ++idx) {
        if (repCursor < replacements.size() && replacements[repCursor].index == idx) {
            for (auto& piece : replacements[repCursor].pieces) {
                if (piece) {
                    rebuilt.push_back(std::move(piece));
                }
            }
            ++repCursor;
        } else if (m_elements[idx]) {
            rebuilt.push_back(std::move(m_elements[idx]));
        }
    }

    m_elements = std::move(rebuilt);
    m_filterRoiCache.clear();
    m_underlayCache.release();
    m_underlayElements.clear();
    m_underlayBaseRev = 0;
    recalculateNextNumbers();

    if (recordUndo) {
        commitUndoSnapshot(std::move(beforeSnap));
    }
    return true;
}

// ─────────────────────────────────────────────────────────────────────────────
// 统一 8 方向控制手柄几何与通用包围盒处理引擎 (HandleGeometry & DefaultBoxHandler)
// ─────────────────────────────────────────────────────────────────────────────

int HandleGeometry::scaledHandleHitHalfSize(float dpiScale, int padding) noexcept {
    const float dpi = std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f, 1.0f, 5.0f);
    const int dpiHit = static_cast<int>(std::lround(static_cast<float>(kDefaultHandleHalfSize) * dpi));
    return (std::max)({kDefaultHandleHalfSize, dpiHit, padding});
}

int HandleGeometry::scaledHandleVisualHalfSize(float dpiScale, int baseHalfSize) noexcept {
    const float dpi = std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f, 1.0f, 5.0f);
    return (std::max)(baseHalfSize, static_cast<int>(std::lround(static_cast<float>(baseHalfSize) * std::sqrt(dpi))));
}

std::array<HandleGeometry::HandlePoint, 8> HandleGeometry::getBoxHandles(const cv::Rect& bbox) {
    const int x = bbox.x;
    const int y = bbox.y;
    const int w = bbox.width;
    const int h = bbox.height;
    const int cx = x + w / 2;
    const int cy = y + h / 2;

    return {{
        { cv::Point(x, y),         HitArea::LT },
        { cv::Point(cx, y),        HitArea::T  },
        { cv::Point(x + w, y),     HitArea::RT },
        { cv::Point(x + w, cy),    HitArea::R  },
        { cv::Point(x + w, y + h), HitArea::RB },
        { cv::Point(cx, y + h),    HitArea::B  },
        { cv::Point(x, y + h),     HitArea::LB },
        { cv::Point(x, cy),        HitArea::L  }
    }};
}

HitArea HandleGeometry::hitTestHandles(const cv::Rect& bbox, cv::Point pt, int handleHalfSize) {
    auto handles = getBoxHandles(bbox);
    const int hw = (std::max)(1, handleHalfSize);

    // 优先检测 4 个角手柄
    static constexpr std::array<size_t, 4> kCorners = {0, 2, 4, 6};
    for (size_t idx : kCorners) {
        const auto& hp = handles[idx];
        cv::Rect hrect(hp.point.x - hw, hp.point.y - hw, hw * 2, hw * 2);
        if (hrect.contains(pt)) return hp.area;
    }

    // 其次检测 4 个边中点手柄
    static constexpr std::array<size_t, 4> kEdges = {1, 3, 5, 7};
    for (size_t idx : kEdges) {
        const auto& hp = handles[idx];
        cv::Rect hrect(hp.point.x - hw, hp.point.y - hw, hw * 2, hw * 2);
        if (hrect.contains(pt)) return hp.area;
    }

    return HitArea::None;
}

HitArea HandleGeometry::hitTestRotatedHandles(const cv::Rect& localBox, float rotationDeg, cv::Point pt,
                                              int handleHalfSize, float dpiScale, int canvasHeight,
                                              bool enableRotateHandle) {
    const int hw = (std::max)(1, handleHalfSize);
    const float dpi = std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f, 1.0f, 5.0f);

    // 1. 最高优先级：顶部（或贴顶自动下翻至底部）棒棒糖旋转圆钮热区
    if (enableRotateHandle && localBox.width >= 4 && localBox.height >= 4) {
        const auto rh = transform2d::computeRotateHandleGeometry(localBox, rotationDeg, dpi, canvasHeight);
        const float knobHitR = (std::max)(static_cast<float>(hw) + 4.0f, 11.0f * std::sqrt(dpi));
        const float distKnob = std::hypot(
            static_cast<float>(pt.x) - rh.knobCenterWorld.x,
            static_cast<float>(pt.y) - rh.knobCenterWorld.y);
        if (distKnob <= knobHitR) {
            return HitArea::Rotate;
        }
    }

    // 2. 将命中点逆旋回局部坐标系，检测 8 方向缩放手柄
    const cv::Point2f center = transform2d::rectCenter(localBox);
    const cv::Point2f localPtF = transform2d::worldToLocal(
        cv::Point2f(static_cast<float>(pt.x), static_cast<float>(pt.y)), center, rotationDeg);
    const cv::Point localPt(static_cast<int>(std::lround(localPtF.x)),
                            static_cast<int>(std::lround(localPtF.y)));

    const HitArea boxHit = hitTestHandles(localBox, localPt, hw);
    if (boxHit != HitArea::None) {
        return boxHit;
    }

    // 3. Figma 隐形外角旋转环带：位于 4 个角点外侧象限（距角点 [hw+1, hw+13*sqrt(dpi)] 且在矩形外侧）
    if (enableRotateHandle && localBox.width >= 8 && localBox.height >= 8) {
        const float minR = static_cast<float>(hw) + 1.0f;
        const float maxR = static_cast<float>(hw) + 13.0f * std::sqrt(dpi);
        const float l = static_cast<float>(localBox.x);
        const float t = static_cast<float>(localBox.y);
        const float r = static_cast<float>(localBox.x + localBox.width);
        const float b = static_cast<float>(localBox.y + localBox.height);

        const bool insideRect = (localPtF.x >= l && localPtF.x <= r && localPtF.y >= t && localPtF.y <= b);
        if (!insideRect) {
            struct CornerCheck { float cx, cy; bool outerZone; };
            const std::array<CornerCheck, 4> corners = {{
                { l, t, localPtF.x <= l + 2.0f && localPtF.y <= t + 2.0f },
                { r, t, localPtF.x >= r - 2.0f && localPtF.y <= t + 2.0f },
                { r, b, localPtF.x >= r - 2.0f && localPtF.y >= b - 2.0f },
                { l, b, localPtF.x <= l + 2.0f && localPtF.y >= b - 2.0f },
            }};
            for (const auto& cc : corners) {
                if (!cc.outerZone) continue;
                const float d = std::hypot(localPtF.x - cc.cx, localPtF.y - cc.cy);
                if (d >= minR && d <= maxR) {
                    return HitArea::Rotate;
                }
            }
        }
    }

    return HitArea::None;
}

void HandleGeometry::renderBoxHandles(cv::Mat& canvas, const cv::Rect& bbox,
                                     const cv::Scalar& activeColor,
                                     int handleHalfSize) {
    cv::rectangle(canvas, bbox, activeColor, 1, cv::LINE_AA);

    const int hw = (std::max)(2, handleHalfSize);
    auto handles = getBoxHandles(bbox);

    for (const auto& hp : handles) {
        cv::Rect hrect(hp.point.x - hw, hp.point.y - hw, hw * 2, hw * 2);
        cv::rectangle(canvas, hrect, cv::Scalar(255, 255, 255), cv::FILLED, cv::LINE_AA);
        cv::rectangle(canvas, hrect, activeColor, 1, cv::LINE_AA);
    }
}

void HandleGeometry::renderEllipseHandles(cv::Mat& canvas, const cv::Rect& localBox, float rotationDeg,
                                          const cv::Scalar& activeColor,
                                          int handleHalfSize, float dpiScale,
                                          bool enableRotateHandle) {
    path_geom::renderEllipseHandles(canvas, localBox, rotationDeg, activeColor,
                                    handleHalfSize, dpiScale, enableRotateHandle);
}

void HandleGeometry::renderFreehandPathHandles(cv::Mat& canvas, const std::vector<cv::Point>& pts,
                                               const cv::Scalar& activeColor,
                                               int handleHalfSize, float dpiScale) {
    path_geom::renderFreehandPathHandles(canvas, pts, activeColor, handleHalfSize, dpiScale);
}

void HandleGeometry::renderRotatedBoxHandles(cv::Mat& canvas, const cv::Rect& localBox, float rotationDeg,
                                             const cv::Scalar& activeColor,
                                             int handleHalfSize, float dpiScale,
                                             bool enableRotateHandle,
                                             bool textStyleHandles,
                                             bool isTextEditing) {
    if (canvas.empty()) return;
    const float dpi = std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f, 1.0f, 5.0f);
    const float sqrtDpi = std::sqrt(dpi);
    const cv::Point2f center = transform2d::rectCenter(localBox);
    const bool rotated = transform2d::isRotated(rotationDeg);
    const int hw = (std::max)(2, handleHalfSize);

    auto drawRotatedQuad = [&](const cv::Rect& rc, const cv::Scalar& fillCol, bool doFill,
                               const cv::Scalar& borderCol, bool doBorder) {
        const auto cf = transform2d::getRotatedCornersF(rc, rotationDeg);
        // 注意：局部矩形 rc 的旋转中心必须是外框 center 还是自身中心？
        // 此辅助函数仅用于绕大框 center 旋转外框或绕自身 center 旋转手柄，调用前显式构造即可
        std::vector<cv::Point> poly;
        poly.reserve(4);
        for (const auto& p : cf) {
            poly.emplace_back(static_cast<int>(std::lround(p.x)), static_cast<int>(std::lround(p.y)));
        }
        if (doFill) {
            cv::fillConvexPoly(canvas, poly, fillCol, cv::LINE_AA);
        }
        if (doBorder) {
            cv::polylines(canvas, poly, true, borderCol, 1, cv::LINE_AA);
        }
    };

    // 1. 旋转后的外围选框轮廓
    if (!textStyleHandles || !isTextEditing) {
        if (!rotated) {
            if (textStyleHandles) {
                cv::rectangle(canvas, cv::Rect(localBox.x - 1, localBox.y - 1, localBox.width + 2, localBox.height + 2),
                              cv::Scalar(255, 255, 255), 1, cv::LINE_AA);
            }
            cv::rectangle(canvas, localBox, activeColor, 1, cv::LINE_AA);
        } else {
            if (textStyleHandles) {
                const cv::Rect haloRc(localBox.x - 1, localBox.y - 1, localBox.width + 2, localBox.height + 2);
                const auto hf = transform2d::getRotatedCornersF(haloRc, rotationDeg);
                std::vector<cv::Point> hpoly;
                hpoly.reserve(4);
                for (const auto& p : hf) {
                    hpoly.emplace_back(static_cast<int>(std::lround(p.x)), static_cast<int>(std::lround(p.y)));
                }
                cv::polylines(canvas, hpoly, true, cv::Scalar(255, 255, 255), 1, cv::LINE_AA);
            }
            drawRotatedQuad(localBox, cv::Scalar(), false, activeColor, true);
        }
    }

    // 2. 顶部（或贴顶自动下翻至底部）棒棒糖旋转柄：细连杆 + 纯白微晶圆钮 + 旋转图标
    if (enableRotateHandle && localBox.width >= 4 && localBox.height >= 4) {
        const auto rh = transform2d::computeRotateHandleGeometry(localBox, rotationDeg, dpi, canvas.rows);
        const cv::Point pStem(static_cast<int>(std::lround(rh.stemStartWorld.x)),
                              static_cast<int>(std::lround(rh.stemStartWorld.y)));
        const cv::Point pKnob(static_cast<int>(std::lround(rh.knobCenterWorld.x)),
                              static_cast<int>(std::lround(rh.knobCenterWorld.y)));
        const int knobR = (std::max)(8, static_cast<int>(std::lround(8.5f * sqrtDpi)));

        // 连杆：纯白防消失外衬 + 主题蓝细杆
        cv::line(canvas, pStem, pKnob, cv::Scalar(255, 255, 255), 3, cv::LINE_AA);
        cv::line(canvas, pStem, pKnob, activeColor, 1, cv::LINE_AA);

        // 微晶圆钮底座：柔和外暗晕 + 纯白瓷面 + 精工蓝边框
        cv::circle(canvas, pKnob, knobR + 1, cv::Scalar(40, 28, 18), 1, cv::LINE_AA);
        cv::circle(canvas, pKnob, knobR, cv::Scalar(255, 255, 255), cv::FILLED, cv::LINE_AA);
        cv::circle(canvas, pKnob, knobR, activeColor, 1, cv::LINE_AA);

        // 圆钮内部 260° 循环弧线 + 精致箭头（随旋转角度同向微转，传达直观旋转语义）
        const int iconR = (std::max)(3, static_cast<int>(std::lround(knobR * 0.48f)));
        const double startAngle = -130.0 + static_cast<double>(rotationDeg);
        const double endAngle = 125.0 + static_cast<double>(rotationDeg);
        cv::ellipse(canvas, pKnob, cv::Size(iconR, iconR), 0.0, startAngle, endAngle, activeColor, 1, cv::LINE_AA);

        const double tipRad = endAngle * (transform2d::kPiD / 180.0);
        const double tipX = static_cast<double>(pKnob.x) + static_cast<double>(iconR) * std::cos(tipRad);
        const double tipY = static_cast<double>(pKnob.y) + static_cast<double>(iconR) * std::sin(tipRad);
        // 切线方向（顺时针）
        const double tx = -std::sin(tipRad);
        const double ty =  std::cos(tipRad);
        const double nx = -ty;
        const double ny =  tx;
        const double wLen = (std::max)(2.4, static_cast<double>(iconR) * 0.65);
        const double wSpread = (std::max)(1.8, static_cast<double>(iconR) * 0.50);
        const cv::Point tipPt(static_cast<int>(std::lround(tipX)), static_cast<int>(std::lround(tipY)));
        const cv::Point wing1(static_cast<int>(std::lround(tipX - tx * wLen + nx * wSpread)),
                              static_cast<int>(std::lround(tipY - ty * wLen + ny * wSpread)));
        const cv::Point wing2(static_cast<int>(std::lround(tipX - tx * wLen - nx * wSpread)),
                              static_cast<int>(std::lround(tipY - ty * wLen - ny * wSpread)));
        cv::line(canvas, tipPt, wing1, activeColor, 1, cv::LINE_AA);
        cv::line(canvas, tipPt, wing2, activeColor, 1, cv::LINE_AA);
    }

    // 3. 绘制 8 方向缩放控制柄（沿元素旋转角精确投影与对齐）
    auto drawHandleAlignedBox = [&](cv::Point2f worldPt, float halfW, float halfH) {
        const std::array<cv::Point2f, 4> localVerts = {{
            {-halfW, -halfH}, {halfW, -halfH}, {halfW, halfH}, {-halfW, halfH}
        }};
        std::vector<cv::Point> poly;
        poly.reserve(4);
        for (const auto& lv : localVerts) {
            const cv::Point2f rv = transform2d::rotateVector(lv, rotationDeg);
            poly.emplace_back(static_cast<int>(std::lround(worldPt.x + rv.x)),
                              static_cast<int>(std::lround(worldPt.y + rv.y)));
        }
        cv::fillConvexPoly(canvas, poly, cv::Scalar(255, 255, 255), cv::LINE_AA);
        cv::polylines(canvas, poly, true, activeColor, 1, cv::LINE_AA);
    };

    const auto handles = getBoxHandles(localBox);
    if (textStyleHandles) {
        const int pillThickHalf = scaledHandleVisualHalfSize(dpi, 2);
        const int pillLenCap = scaledHandleVisualHalfSize(dpi, 7);
        const int pillLenMin = scaledHandleVisualHalfSize(dpi, 4);
        for (const auto& hp : handles) {
            const cv::Point2f wp = transform2d::localToWorld(
                cv::Point2f(static_cast<float>(hp.point.x), static_cast<float>(hp.point.y)), center, rotationDeg);
            if (hp.area == HitArea::L || hp.area == HitArea::R) {
                const int pillHalfH = (std::min)(pillLenCap, (std::max)(pillLenMin, localBox.height / 4));
                drawHandleAlignedBox(wp, static_cast<float>(pillThickHalf), static_cast<float>(pillHalfH));
            } else if (hp.area == HitArea::T || hp.area == HitArea::B) {
                const int pillHalfW = (std::min)(pillLenCap, (std::max)(pillLenMin, localBox.width / 4));
                drawHandleAlignedBox(wp, static_cast<float>(pillHalfW), static_cast<float>(pillThickHalf));
            } else {
                const cv::Point wpi(static_cast<int>(std::lround(wp.x)), static_cast<int>(std::lround(wp.y)));
                cv::circle(canvas, wpi, hw + 1, cv::Scalar(255, 255, 255), cv::FILLED, cv::LINE_AA);
                cv::circle(canvas, wpi, hw, activeColor, 1, cv::LINE_AA);
            }
        }
    } else {
        for (const auto& hp : handles) {
            const cv::Point2f wp = transform2d::localToWorld(
                cv::Point2f(static_cast<float>(hp.point.x), static_cast<float>(hp.point.y)), center, rotationDeg);
            if (!rotated) {
                const cv::Point wpi(static_cast<int>(std::lround(wp.x)), static_cast<int>(std::lround(wp.y)));
                cv::Rect hrect(wpi.x - hw, wpi.y - hw, hw * 2, hw * 2);
                cv::rectangle(canvas, hrect, cv::Scalar(255, 255, 255), cv::FILLED, cv::LINE_AA);
                cv::rectangle(canvas, hrect, activeColor, 1, cv::LINE_AA);
            } else {
                drawHandleAlignedBox(wp, static_cast<float>(hw), static_cast<float>(hw));
            }
        }
    }
}

cv::Rect HandleGeometry::computeResizedRect(const cv::Rect& originalRect, int dx, int dy, HitArea handle,
                                           int minW, int minH) {
    int l = originalRect.x;
    int t = originalRect.y;
    int r = originalRect.x + originalRect.width;
    int b = originalRect.y + originalRect.height;

    switch (handle) {
        case HitArea::LT: l += dx; t += dy; break;
        case HitArea::T:  t += dy; break;
        case HitArea::RT: r += dx; t += dy; break;
        case HitArea::R:  r += dx; break;
        case HitArea::RB: r += dx; b += dy; break;
        case HitArea::B:  b += dy; break;
        case HitArea::LB: l += dx; b += dy; break;
        case HitArea::L:  l += dx; break;
        default: break;
    }

    if (r - l < minW) {
        if (handle == HitArea::L || handle == HitArea::LT || handle == HitArea::LB) {
            l = r - minW;
        } else {
            r = l + minW;
        }
    }
    if (b - t < minH) {
        if (handle == HitArea::T || handle == HitArea::LT || handle == HitArea::RT) {
            t = b - minH;
        } else {
            b = t + minH;
        }
    }

    return cv::Rect(l, t, r - l, b - t);
}

int HandleGeometry::computeScalarDelta(int dx, int dy, HitArea handle) {
    switch (handle) {
        case HitArea::R:  return dx;
        case HitArea::L:  return -dx;
        case HitArea::B:  return dy;
        case HitArea::T:  return -dy;
        case HitArea::RB: return static_cast<int>(std::round((dx + dy) * 0.5f));
        case HitArea::LT: return static_cast<int>(std::round((-dx - dy) * 0.5f));
        case HitArea::RT: return static_cast<int>(std::round((dx - dy) * 0.5f));
        case HitArea::LB: return static_cast<int>(std::round((-dx + dy) * 0.5f));
        default: return 0;
    }
}

cv::Point HandleGeometry::computeAnchoredOrigin(const cv::Point& currentOrigin, int dW, int dH, HitArea handle) {
    cv::Point origin = currentOrigin;
    switch (handle) {
        case HitArea::R:
            // 右边拉伸：左边固定，垂直中心绝对锚定
            origin.y -= dH / 2;
            break;
        case HitArea::L:
            // 左边拉伸：右边固定，垂直中心绝对锚定
            origin.x -= dW;
            origin.y -= dH / 2;
            break;
        case HitArea::B:
            // 下边拉伸：顶边固定，水平中心绝对锚定
            origin.x -= dW / 2;
            break;
        case HitArea::T:
            // 上边拉伸：底边固定，水平中心绝对锚定
            origin.x -= dW / 2;
            origin.y -= dH;
            break;
        case HitArea::RB:
            // 右下角拉伸：左上角固定
            break;
        case HitArea::LT:
            // 左上角拉伸：右下角固定
            origin.x -= dW;
            origin.y -= dH;
            break;
        case HitArea::RT:
            // 右上角拉伸：左下角固定
            origin.y -= dH;
            break;
        case HitArea::LB:
            // 左下角拉伸：右上角固定
            origin.x -= dW;
            break;
        default:
            break;
    }
    return origin;
}

cv::Rect DefaultBoxHandler::getBoundingBox(const MarkupElement& element) const {
    int x1 = (std::min)(element.startPt.x, element.endPt.x);
    int y1 = (std::min)(element.startPt.y, element.endPt.y);
    int x2 = (std::max)(element.startPt.x, element.endPt.x);
    int y2 = (std::max)(element.startPt.y, element.endPt.y);
    return cv::Rect(x1, y1, x2 - x1, y2 - y1);
}

HitArea DefaultBoxHandler::hitTestHandles(const MarkupElement& element, cv::Point pt, int padding) const {
    if (!element.isActive) return HitArea::None;
    cv::Rect bbox = getBoundingBox(element);
    int hw = HandleGeometry::scaledHandleHitHalfSize(element.dpiScale, padding);
    return HandleGeometry::hitTestRotatedHandles(
        bbox, element.rotationDeg, pt, hw, element.dpiScale, 0, element.supportsRotation());
}

HitArea DefaultBoxHandler::hitTest(const MarkupElement& element, cv::Point pt, int padding) const {
    cv::Rect bbox = getBoundingBox(element);
    if (element.isActive) {
        HitArea h = hitTestHandles(element, pt, padding);
        if (h != HitArea::None) return h;
    }
    const cv::Point testPt = (element.supportsRotation() && transform2d::isRotated(element.rotationDeg))
        ? transform2d::worldToLocalInt(pt, transform2d::rectCenter(bbox), element.rotationDeg)
        : pt;
    int p = (std::max)(padding, 6);
    cv::Rect expandedBox(bbox.x - p, bbox.y - p, bbox.width + p * 2, bbox.height + p * 2);
    if (expandedBox.contains(testPt)) return HitArea::Body;
    return HitArea::None;
}

void DefaultBoxHandler::resize(MarkupElement& element, int dx, int dy, HitArea handle) const {
    cv::Rect origBox = getBoundingBox(element);
    cv::Rect newBox;
    if (element.supportsRotation() && transform2d::isRotated(element.rotationDeg)) {
        newBox = transform2d::computeAnchoredRotatedResize(
            origBox, element.rotationDeg, dx, dy, static_cast<int>(handle),
            HandleGeometry::kDefaultMinBoxSize, HandleGeometry::kDefaultMinBoxSize);
    } else {
        newBox = HandleGeometry::computeResizedRect(origBox, dx, dy, handle,
                                                    HandleGeometry::kDefaultMinBoxSize,
                                                    HandleGeometry::kDefaultMinBoxSize);
    }
    element.startPt = cv::Point(newBox.x, newBox.y);
    element.endPt = cv::Point(newBox.x + newBox.width, newBox.y + newBox.height);
    LOG_DEBUG("MarkupEngine: DefaultBoxHandler::resize tool={}, handle={}, dx={}, dy={}, bounds=[{},{},{},{}]",
              static_cast<int>(element.tool), static_cast<int>(handle), dx, dy,
              newBox.x, newBox.y, newBox.x + newBox.width, newBox.y + newBox.height);
}

void DefaultBoxHandler::renderActiveHandles(cv::Mat& canvas, const MarkupElement& element) const {
    cv::Rect bbox = getBoundingBox(element);
    const int hw = HandleGeometry::scaledHandleVisualHalfSize(element.dpiScale, 5);
    HandleGeometry::renderRotatedBoxHandles(
        canvas, bbox, element.rotationDeg, cv::Scalar(255, 140, 0), hw,
        element.dpiScale, element.supportsRotation());
}

// ─────────────────────────────────────────────────────────────────────────────
// 渲染
// ─────────────────────────────────────────────────────────────────────────────

MarkupToolRegistry& MarkupToolRegistry::instance() {
    static MarkupToolRegistry s_instance;
    return s_instance;
}

MarkupToolRegistry::MarkupToolRegistry() {
    markup_detail::registerShapeMarkupHandlers(*this);
    markup_detail::registerEffectMarkupHandlers(*this);
}

void MarkupToolRegistry::registerHandler(MarkupTool tool, std::shared_ptr<IMarkupToolHandler> handler) {
    m_handlers[tool] = std::move(handler);
}

const IMarkupToolHandler* MarkupToolRegistry::getHandler(MarkupTool tool) const {
    auto it = m_handlers.find(tool);
    if (it != m_handlers.end()) {
        return it->second.get();
    }
    return nullptr;
}

namespace {

uint64_t computeSampledRoiChecksum(const cv::Mat& canvas, const cv::Rect& sampleRect) noexcept {
    if (canvas.empty() || sampleRect.width <= 0 || sampleRect.height <= 0) return 0;
    uint64_t hash = 14695981039346656037ULL;
    const int stepY = (std::max)(1, sampleRect.height / 16);
    const int stepX = (std::max)(1, sampleRect.width / 16);
    const int ch = canvas.channels();
    for (int y = sampleRect.y; y < sampleRect.y + sampleRect.height; y += stepY) {
        const uchar* row = canvas.ptr<uchar>(y);
        for (int x = sampleRect.x; x < sampleRect.x + sampleRect.width; x += stepX) {
            const uchar* px = row + static_cast<size_t>(x) * static_cast<size_t>(ch);
            for (int c = 0; c < ch; ++c) {
                hash ^= static_cast<uint64_t>(px[c]);
                hash *= 1099511628211ULL;
            }
        }
    }
    return hash;
}

} // namespace

void MarkupEngine::renderFilterElementCached(cv::Mat& canvas, const MarkupElement& elem) const {
    const auto* handler = MarkupToolRegistry::instance().getHandler(elem.tool);
    if (!handler || canvas.empty()) return;

    const bool isFreehand = elem.isFreehandMask && !elem.penPoints.empty();
    cv::Rect localBox;
    if (isFreehand) {
        localBox = handler->getBoundingBox(elem);
        if (localBox.width <= 0 || localBox.height <= 0) return;
    } else {
        const int rawX1 = (std::min)(elem.startPt.x, elem.endPt.x);
        const int rawY1 = (std::min)(elem.startPt.y, elem.endPt.y);
        const int rawX2 = (std::max)(elem.startPt.x, elem.endPt.x);
        const int rawY2 = (std::max)(elem.startPt.y, elem.endPt.y);
        if (rawX2 <= rawX1 || rawY2 <= rawY1) return;
        localBox = cv::Rect(rawX1, rawY1, rawX2 - rawX1, rawY2 - rawY1);
    }

    const cv::Rect canvasBounds(0, 0, canvas.cols, canvas.rows);
    const bool rotated = !isFreehand && transform2d::isRotated(elem.rotationDeg);
    const cv::Rect dstRoi = rotated
        ? (transform2d::computeWorldAabb(localBox, elem.rotationDeg, 2) & canvasBounds)
        : (localBox & canvasBounds);
    if (dstRoi.width <= 0 || dstRoi.height <= 0) return;

    const int paramVal = (elem.tool == MarkupTool::Inpaint) ? elem.inpaintRadius : elem.mosaicBlockSize;
    const uint64_t ptsHash = isFreehand ? hashPointVector(elem.penPoints) : 0ULL;

    cv::Rect sampleRoi = dstRoi;
    if (elem.tool == MarkupTool::Inpaint) {
        const int pad = computeInpaintContextPadding(dstRoi.width, dstRoi.height, elem.inpaintRadius, false);
        sampleRoi = cv::Rect(dstRoi.x - pad, dstRoi.y - pad, dstRoi.width + pad * 2, dstRoi.height + pad * 2) &
                    canvasBounds;
    }

    const uint8_t minRequiredTier = (elem.tool == MarkupTool::Inpaint)
        ? static_cast<uint8_t>(m_interactivePreview ? InpaintQualityTier::InteractivePreview : InpaintQualityTier::FastTelea)
        : 1u;

    if (elem.id != 0) {
        const uint64_t checksum = computeSampledRoiChecksum(canvas, sampleRoi);
        auto it = m_filterRoiCache.find(elem.id);
        if (it != m_filterRoiCache.end()) {
            const auto& entry = it->second;
            if (entry.tool == elem.tool &&
                entry.isFreehandMask == isFreehand &&
                entry.pointCount == (isFreehand ? elem.penPoints.size() : 0u) &&
                entry.pointsHash == ptsHash &&
                (!isFreehand || std::abs(entry.brushThickness - elem.thickness) <= 1e-2f) &&
                entry.dstRoi == dstRoi &&
                entry.localBox == localBox &&
                std::abs(entry.rotationDeg - elem.rotationDeg) <= 1e-2f &&
                entry.paramValue == paramVal &&
                entry.channels == canvas.channels() &&
                entry.inputChecksum == checksum &&
                entry.qualityTier >= minRequiredTier &&
                entry.resultPatch.size() == dstRoi.size() &&
                entry.resultPatch.type() == canvas.type()) {
                entry.resultPatch.copyTo(canvas(dstRoi));
                return;
            }
        }

        uint8_t renderedTier = 1u;
        if (elem.tool == MarkupTool::Inpaint) {
            renderedTier = static_cast<uint8_t>(renderInpaintElementWithPipeline(
                canvas, elem, m_interactivePreview, m_asyncRefineCallback));
        } else {
            handler->render(canvas, elem);
        }

        if (m_filterRoiCache.size() > 64) {
            m_filterRoiCache.clear();
        }
        FilterRoiCacheEntry updated;
        updated.tool = elem.tool;
        updated.dstRoi = dstRoi;
        updated.localBox = localBox;
        updated.rotationDeg = elem.rotationDeg;
        updated.paramValue = paramVal;
        updated.channels = canvas.channels();
        updated.inputChecksum = checksum;
        updated.qualityTier = renderedTier;
        updated.isFreehandMask = isFreehand;
        updated.pointCount = isFreehand ? elem.penPoints.size() : 0u;
        updated.pointsHash = ptsHash;
        updated.brushThickness = elem.thickness;
        updated.resultPatch = canvas(dstRoi).clone();
        m_filterRoiCache[elem.id] = std::move(updated);
        return;
    }

    if (elem.tool == MarkupTool::Inpaint) {
        (void)renderInpaintElementWithPipeline(canvas, elem, m_interactivePreview, m_asyncRefineCallback);
    } else {
        handler->render(canvas, elem);
    }
}

void MarkupEngine::renderSubset(cv::Mat& canvas, size_t count, bool includeActiveHandles, uint32_t excludeId) const {
    if (canvas.empty() || m_elements.empty() || count == 0) return;
    const size_t limit = (std::min)(count, m_elements.size());

    auto isBaseFilterTool = [](MarkupTool t) noexcept {
        return t == MarkupTool::Mosaic || t == MarkupTool::Blur || t == MarkupTool::Inpaint;
    };

    std::vector<const MarkupElement*> spotlights;
    for (size_t i = 0; i < limit; ++i) {
        const auto& elem = m_elements[i];
        if (!elem || (excludeId != 0 && elem->id == excludeId)) continue;
        if (elem->tool == MarkupTool::Spotlight) {
            spotlights.push_back(elem.get());
        } else if (isBaseFilterTool(elem->tool)) {
            renderFilterElementCached(canvas, *elem);
        }
    }

    // 聚光灯联合遮罩层：多区域求亮区并集一次性弱化背景，且保证后续前景箭头/文字/序号始终明亮清晰
    if (!spotlights.empty()) {
        markup_detail::renderUnifiedSpotlights(canvas, spotlights);
    }

    auto syncTextWrapWidthForCanvas = [](const cv::Mat& targetCanvas, const MarkupElement& element) {
        if (element.tool != MarkupTool::Text || element.hasCustomTextWidth || targetCanvas.cols <= 0) return;
        const float maxW = CaptureTextEditor::computeAvailableBoxWidth(
            targetCanvas.cols, element.startPt.x, element.fontSize);
        if (std::abs(element.textMaxWidth - maxW) > 0.5f) {
            auto& mut = const_cast<MarkupElement&>(element);
            mut.textMaxWidth = maxW;
            mut.textRenderSize = cv::Size(0, 0);
        }
    };

    auto renderWithColorOpacity = [&](cv::Mat& targetCanvas, const IMarkupToolHandler* handler, const MarkupElement& element) {
        if (!handler || targetCanvas.empty()) return;
        // 必须在半透明 ROI 局部裁剪之前按完整画布宽度同步换行宽度，杜绝局部 ROI 宽度误导软换行
        syncTextWrapWidthForCanvas(targetCanvas, element);
        if (element.color.a == 0 || element.color.a >= 255 ||
            element.tool == MarkupTool::Highlight ||
            element.tool == MarkupTool::Magnifier ||
            element.tool == MarkupTool::Watermark ||
            element.tool == MarkupTool::Spotlight ||
            element.tool == MarkupTool::Mosaic ||
            element.tool == MarkupTool::Blur ||
            element.tool == MarkupTool::Inpaint) {
            handler->render(targetCanvas, element);
            return;
        }
        const cv::Rect rawBox = (element.supportsRotation() && transform2d::isRotated(element.rotationDeg))
            ? transform2d::computeWorldAabb(handler->getBoundingBox(element), element.rotationDeg)
            : handler->getBoundingBox(element);
        const float effDpi = resolveElementDpiScale(element.dpiScale);
        const float physThick = resolvePhysicalStrokeWidth(element.thickness, element.dpiScale, 1.0f);
        const int pad = (std::max)(static_cast<int>(std::ceil(48.0f * effDpi)),
                                   static_cast<int>(std::ceil(physThick * 8.0f + element.fontSize * 1.5f)));
        const cv::Rect expanded(rawBox.x - pad, rawBox.y - pad, rawBox.width + pad * 2, rawBox.height + pad * 2);
        const cv::Rect roi = expanded & cv::Rect(0, 0, targetCanvas.cols, targetCanvas.rows);
        if (roi.width <= 0 || roi.height <= 0) {
            return;
        }
        const double alpha = std::clamp(static_cast<double>(element.color.a) / 255.0, 0.05, 1.0);
        cv::Mat dstRoi = targetCanvas(roi);
        cv::Mat layerRoi = dstRoi.clone();
        MarkupElement localElem = element;
        localElem.moveBy(-roi.x, -roi.y);
        handler->render(layerRoi, localElem);
        if (element.tool == MarkupTool::Text && localElem.textRenderSize.width > 0 && localElem.textRenderSize.height > 0) {
            const_cast<MarkupElement&>(element).textRenderSize = localElem.textRenderSize;
            const_cast<MarkupElement&>(element).endPt =
                cv::Point(element.startPt.x + localElem.textRenderSize.width,
                          element.startPt.y + localElem.textRenderSize.height);
        }
        cv::addWeighted(layerRoi, alpha, dstRoi, 1.0 - alpha, 0.0, dstRoi);
    };

    for (size_t i = 0; i < limit; ++i) {
        const auto& elem = m_elements[i];
        if (!elem || (excludeId != 0 && elem->id == excludeId) ||
            elem->tool == MarkupTool::Spotlight || isBaseFilterTool(elem->tool)) continue;
        if (const auto* handler = MarkupToolRegistry::instance().getHandler(elem->tool)) {
            renderWithColorOpacity(canvas, handler, *elem);
        }
    }

    if (includeActiveHandles) {
        for (size_t i = 0; i < limit; ++i) {
            const auto& elem = m_elements[i];
            if (elem && elem->isActive && !(excludeId != 0 && elem->id == excludeId)) {
                if (const auto* handler = MarkupToolRegistry::instance().getHandler(elem->tool)) {
                    handler->renderActiveHandles(canvas, *elem);
                }
            }
        }
    }
}

void MarkupEngine::renderAll(cv::Mat& canvas, bool includeActiveHandles) const {
    renderSubset(canvas, m_elements.size(), includeActiveHandles);
}

void MarkupEngine::renderElement(cv::Mat& canvas, const MarkupElement& element, bool includeActiveHandles) const {
    if (canvas.empty()) return;
    if (const auto* handler = MarkupToolRegistry::instance().getHandler(element.tool)) {
        if (element.tool == MarkupTool::Text && !element.hasCustomTextWidth && canvas.cols > 0) {
            const float maxW = CaptureTextEditor::computeAvailableBoxWidth(
                canvas.cols, element.startPt.x, element.fontSize);
            if (std::abs(element.textMaxWidth - maxW) > 0.5f) {
                auto& mut = const_cast<MarkupElement&>(element);
                mut.textMaxWidth = maxW;
                mut.textRenderSize = cv::Size(0, 0);
            }
        }
        if (element.color.a > 0 && element.color.a < 255 &&
            element.tool != MarkupTool::Highlight &&
            element.tool != MarkupTool::Magnifier &&
            element.tool != MarkupTool::Watermark &&
            element.tool != MarkupTool::Spotlight &&
            element.tool != MarkupTool::Mosaic &&
            element.tool != MarkupTool::Blur &&
            element.tool != MarkupTool::Inpaint) {
            const cv::Rect rawBox = (element.supportsRotation() && transform2d::isRotated(element.rotationDeg))
            ? transform2d::computeWorldAabb(handler->getBoundingBox(element), element.rotationDeg)
            : handler->getBoundingBox(element);
            const float effDpi = resolveElementDpiScale(element.dpiScale);
        const float physThick = resolvePhysicalStrokeWidth(element.thickness, element.dpiScale, 1.0f);
        const int pad = (std::max)(static_cast<int>(std::ceil(48.0f * effDpi)),
                                   static_cast<int>(std::ceil(physThick * 8.0f + element.fontSize * 1.5f)));
            const cv::Rect expanded(rawBox.x - pad, rawBox.y - pad, rawBox.width + pad * 2, rawBox.height + pad * 2);
            const cv::Rect roi = expanded & cv::Rect(0, 0, canvas.cols, canvas.rows);
            if (roi.width > 0 && roi.height > 0) {
                const double alpha = std::clamp(static_cast<double>(element.color.a) / 255.0, 0.05, 1.0);
                cv::Mat dstRoi = canvas(roi);
                cv::Mat layerRoi = dstRoi.clone();
                MarkupElement localElem = element;
                localElem.moveBy(-roi.x, -roi.y);
                handler->render(layerRoi, localElem);
                if (element.tool == MarkupTool::Text && localElem.textRenderSize.width > 0 && localElem.textRenderSize.height > 0) {
                    const_cast<MarkupElement&>(element).textRenderSize = localElem.textRenderSize;
                    const_cast<MarkupElement&>(element).endPt =
                        cv::Point(element.startPt.x + localElem.textRenderSize.width,
                                  element.startPt.y + localElem.textRenderSize.height);
                }
                cv::addWeighted(layerRoi, alpha, dstRoi, 1.0 - alpha, 0.0, dstRoi);
            }
        } else if (element.tool == MarkupTool::Mosaic ||
                   element.tool == MarkupTool::Blur ||
                   element.tool == MarkupTool::Inpaint) {
            renderFilterElementCached(canvas, element);
        } else {
            handler->render(canvas, element);
        }
        if (includeActiveHandles && element.isActive) {
            handler->renderActiveHandles(canvas, element);
        }
    }
}

void MarkupEngine::renderTextHighlightPreview(cv::Mat& canvas,
                                              const std::vector<cv::Rect>& spans,
                                              MarkupColor color) {
    renderTextSpansHighlightImpl(canvas, spans, color);
}

void MarkupEngine::renderTextUnderlinePreview(cv::Mat& canvas,
                                              const std::vector<cv::Rect>& spans,
                                              MarkupColor color,
                                              LineStyle style,
                                              float thickness) {
    renderTextSpansUnderlineImpl(canvas, spans, color, style, thickness);
}

}  // namespace tools3000::capture
