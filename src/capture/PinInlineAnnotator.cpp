// ─────────────────────────────────────────────────────────────────────────────
// PinInlineAnnotator.cpp — 贴图原地非模态二次标注会话引擎实现 (Issue #155)
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/PinInlineAnnotator.h"

#include "core/i18n/UiI18n.h"
#include "core/utils/WinUtils.h"

#include <algorithm>
#include <cmath>
#include <format>

namespace tools3000::capture {

namespace {

constexpr std::array<float, 3> kThicknessSteps = {2.0f, 4.0f, 7.0f};

D2D1_COLOR_F toD2DColor(const MarkupColor& c, float alphaOverride = -1.0f) noexcept {
    const float a = (alphaOverride >= 0.0f) ? alphaOverride : (static_cast<float>(c.a) / 255.0f);
    return D2D1::ColorF(
        static_cast<float>(c.r) / 255.0f,
        static_cast<float>(c.g) / 255.0f,
        static_cast<float>(c.b) / 255.0f,
        a);
}

void popLastUtf8Codepoint(std::string& s) noexcept {
    while (!s.empty()) {
        const unsigned char b = static_cast<unsigned char>(s.back());
        s.pop_back();
        if ((b & 0xC0u) != 0x80u) {
            break;
        }
    }
}

cv::Rect elementImageRect(const MarkupElement& el, int imgW, int imgH) noexcept {
    if (!el.penPoints.empty()) {
        int minX = el.penPoints[0].x, maxX = el.penPoints[0].x;
        int minY = el.penPoints[0].y, maxY = el.penPoints[0].y;
        for (const auto& p : el.penPoints) {
            minX = (std::min)(minX, p.x);
            maxX = (std::max)(maxX, p.x);
            minY = (std::min)(minY, p.y);
            maxY = (std::max)(maxY, p.y);
        }
        const int pad = (std::max)(8, static_cast<int>(std::ceil(el.thickness * 1.5f)));
        return cv::Rect(minX - pad, minY - pad, (maxX - minX) + pad * 2, (maxY - minY) + pad * 2);
    }
    if (el.tool == MarkupTool::Number) {
        const int r = (std::max)(14, static_cast<int>(std::lround(14.0f * (std::max)(0.6f, el.numberSizeScale))));
        return cv::Rect(el.startPt.x - r, el.startPt.y - r, r * 2, r * 2);
    }
    if (el.tool == MarkupTool::Text) {
        const int w = (el.textRenderSize.width > 12)
            ? el.textRenderSize.width
            : (std::max)(90, static_cast<int>(el.text.size() * el.fontSize * 0.58f) + 28);
        const int h = (el.textRenderSize.height > 12)
            ? el.textRenderSize.height
            : (std::max)(30, static_cast<int>(el.fontSize * 1.65f) + 12);
        return cv::Rect(
            std::clamp(el.startPt.x, 0, (std::max)(0, imgW - 1)),
            std::clamp(el.startPt.y, 0, (std::max)(0, imgH - 1)),
            w, h);
    }
    const int x1 = (std::min)(el.startPt.x, el.endPt.x);
    const int y1 = (std::min)(el.startPt.y, el.endPt.y);
    const int x2 = (std::max)(el.startPt.x, el.endPt.x);
    const int y2 = (std::max)(el.startPt.y, el.endPt.y);
    const int pad = (std::max)(6, static_cast<int>(std::ceil(el.thickness)));
    return cv::Rect(x1 - pad, y1 - pad, (std::max)(1, x2 - x1) + pad * 2, (std::max)(1, y2 - y1) + pad * 2);
}

void drawArrowPreviewD2D(
    ID2D1RenderTarget* rt,
    ID2D1SolidColorBrush* br,
    D2D1_POINT_2F p1,
    D2D1_POINT_2F p2,
    float strokeW) {
    rt->DrawLine(p1, p2, br, strokeW);
    const float dx = p2.x - p1.x;
    const float dy = p2.y - p1.y;
    const float len = std::hypot(dx, dy);
    if (len < 6.0f) return;
    const float ux = dx / len;
    const float uy = dy / len;
    const float headLen = std::clamp(strokeW * 3.8f, 10.0f, 26.0f);
    const float headW = headLen * 0.55f;
    const D2D1_POINT_2F leftPt = D2D1::Point2F(
        p2.x - ux * headLen - uy * headW,
        p2.y - uy * headLen + ux * headW);
    const D2D1_POINT_2F rightPt = D2D1::Point2F(
        p2.x - ux * headLen + uy * headW,
        p2.y - uy * headLen - ux * headW);
    rt->DrawLine(p2, leftPt, br, strokeW);
    rt->DrawLine(p2, rightPt, br, strokeW);
}

}  // namespace

const std::array<MarkupColor, PinInlineAnnotator::kPaletteSize>& PinInlineAnnotator::palette() noexcept {
    static const std::array<MarkupColor, kPaletteSize> kColors = {
        MarkupColor::Red(),
        MarkupColor::Orange(),
        MarkupColor::Yellow(),
        MarkupColor::Green(),
        MarkupColor::Blue(),
    };
    return kColors;
}

cv::Point PinInlineAnnotator::clientToImage(
    POINT clientPt, int clientW, int clientH, int imgW, int imgH) noexcept {
    if (clientW <= 0 || clientH <= 0 || imgW <= 0 || imgH <= 0) {
        return {0, 0};
    }
    const double nx = static_cast<double>(clientPt.x) / static_cast<double>(clientW);
    const double ny = static_cast<double>(clientPt.y) / static_cast<double>(clientH);
    const int ix = std::clamp(static_cast<int>(std::lround(nx * imgW)), 0, imgW - 1);
    const int iy = std::clamp(static_cast<int>(std::lround(ny * imgH)), 0, imgH - 1);
    return {ix, iy};
}

D2D1_POINT_2F PinInlineAnnotator::imageToClient(
    cv::Point imgPt, float clientW, float clientH, int imgW, int imgH) noexcept {
    if (imgW <= 0 || imgH <= 0) return D2D1::Point2F(0.0f, 0.0f);
    const float sx = clientW / static_cast<float>(imgW);
    const float sy = clientH / static_cast<float>(imgH);
    return D2D1::Point2F(static_cast<float>(imgPt.x) * sx, static_cast<float>(imgPt.y) * sy);
}

D2D1_RECT_F PinInlineAnnotator::elementClientBounds(
    const MarkupElement& elem, float clientW, float clientH, int imgW, int imgH) noexcept {
    const cv::Rect ir = elementImageRect(elem, imgW, imgH);
    const D2D1_POINT_2F tl = imageToClient({ir.x, ir.y}, clientW, clientH, imgW, imgH);
    const D2D1_POINT_2F br = imageToClient({ir.x + ir.width, ir.y + ir.height}, clientW, clientH, imgW, imgH);
    return D2D1::RectF(tl.x, tl.y, br.x, br.y);
}

void PinInlineAnnotator::begin(const std::vector<MarkupElement>& currentElements) {
    m_active = true;
    m_initialSnapshot = currentElements;
    m_isDrawing = false;
    m_draft = {};
    m_selectedIndex = -1;
    m_isMovingElement = false;
    m_movePushedUndo = false;
    m_editingTextIndex = -1;
    m_editingTextWasNew = false;
    if (m_tool == PinInlineTool::SelectMove) {
        m_tool = PinInlineTool::Rectangle;
    }
}

std::vector<MarkupElement> PinInlineAnnotator::cancelAndRestoreSnapshot() {
    m_active = false;
    m_isDrawing = false;
    m_isMovingElement = false;
    m_selectedIndex = -1;
    m_editingTextIndex = -1;
    m_editingTextWasNew = false;
    std::vector<MarkupElement> restored = std::move(m_initialSnapshot);
    m_initialSnapshot.clear();
    return restored;
}

void PinInlineAnnotator::finishCommit(std::vector<MarkupElement>& elements) {
    (void)commitActiveTextIfNeeded(elements, /*removeIfEmpty=*/true);
    for (auto& el : elements) {
        el.isActive = false;
        el.isEditing = false;
    }
    m_active = false;
    m_isDrawing = false;
    m_isMovingElement = false;
    m_selectedIndex = -1;
    m_editingTextIndex = -1;
    m_editingTextWasNew = false;
    m_initialSnapshot.clear();
}

int PinInlineAnnotator::computeNextNumber(const std::vector<MarkupElement>& elements) noexcept {
    int maxNum = 0;
    for (const auto& el : elements) {
        if (el.tool == MarkupTool::Number && el.numberValue > maxNum) {
            maxNum = el.numberValue;
        }
    }
    return maxNum + 1;
}

bool PinInlineAnnotator::commitActiveTextIfNeeded(std::vector<MarkupElement>& elements, bool removeIfEmpty) {
    if (m_editingTextIndex < 0) return false;
    bool mutated = false;
    if (m_editingTextIndex < static_cast<int>(elements.size())) {
        auto& el = elements[static_cast<size_t>(m_editingTextIndex)];
        el.isEditing = false;
        if (removeIfEmpty && el.text.empty()) {
            elements.erase(elements.begin() + m_editingTextIndex);
            if (m_selectedIndex == m_editingTextIndex) {
                m_selectedIndex = -1;
            } else if (m_selectedIndex > m_editingTextIndex) {
                --m_selectedIndex;
            }
            mutated = true;
        }
    }
    m_editingTextIndex = -1;
    m_editingTextWasNew = false;
    return mutated;
}

MarkupElement PinInlineAnnotator::makeTemplateElement(
    MarkupTool tool, cv::Point startImgPt, int imgW, int imgH) const {
    MarkupElement el{};
    el.tool = tool;
    el.color = palette()[static_cast<size_t>(std::clamp(m_colorIndex, 0, static_cast<int>(kPaletteSize) - 1))];
    el.thickness = m_thickness;
    el.startPt = startImgPt;
    el.endPt = startImgPt;
    el.arrowStyle = ArrowStyle::Tech;
    el.startCap = LineCapStyle::None;
    el.endCap = LineCapStyle::StealthArrow;
    if (tool == MarkupTool::Highlight) {
        el.thickness = (std::max)(14.0f, m_thickness * 3.5f);
        el.color.a = 110;
    } else if (tool == MarkupTool::Mosaic) {
        el.mosaicBlockSize = (std::max)(8, static_cast<int>(std::lround(m_thickness * 3.0f)));
    } else if (tool == MarkupTool::Text) {
        // 统一继承高反差现代文字标注默认风格（纯白底卡片 + 彩色描边外框 + 饱满粗体字，清晰醒目）
        el.fontSize = std::clamp(static_cast<float>((std::min)(imgW, imgH)) * 0.042f, 18.0f, 34.0f);
        el.fontBold = true;
        el.textBoxFill = true;
        el.textBoxFillColor = MarkupColor::White();
        el.textBoxBorder = true;
        el.textBoxBorderColor = el.color;
        el.textBoxBorderWidth = 2.0f;
        el.textBoxCornerRadius = 6.0f;
        el.textShadow = true;
        el.color = MarkupColor::Black();
        el.isEditing = true;
        el.isActive = true;
    } else if (tool == MarkupTool::Pen) {
        el.penPoints.push_back(startImgPt);
    }
    return el;
}

void PinInlineAnnotator::constrainLineOrShapeEnd(cv::Point startPt, cv::Point& endPt, bool isShape) noexcept {
    const int dx = endPt.x - startPt.x;
    const int dy = endPt.y - startPt.y;
    if (isShape) {
        const int side = (std::max)(std::abs(dx), std::abs(dy));
        endPt.x = startPt.x + (dx >= 0 ? side : -side);
        endPt.y = startPt.y + (dy >= 0 ? side : -side);
    } else {
        const double angle = std::atan2(static_cast<double>(dy), static_cast<double>(dx));
        const double snapped = std::round(angle / (3.14159265358979323846 / 4.0)) * (3.14159265358979323846 / 4.0);
        const double dist = std::hypot(static_cast<double>(dx), static_cast<double>(dy));
        endPt.x = startPt.x + static_cast<int>(std::lround(std::cos(snapped) * dist));
        endPt.y = startPt.y + static_cast<int>(std::lround(std::sin(snapped) * dist));
    }
}

int PinInlineAnnotator::hitTestElement(
    const std::vector<MarkupElement>& elements,
    cv::Point imgPt,
    int imgW, int imgH) noexcept {
    for (int i = static_cast<int>(elements.size()) - 1; i >= 0; --i) {
        const cv::Rect r = elementImageRect(elements[static_cast<size_t>(i)], imgW, imgH);
        if (imgPt.x >= r.x && imgPt.x <= r.x + r.width &&
            imgPt.y >= r.y && imgPt.y <= r.y + r.height) {
            return i;
        }
    }
    return -1;
}

void PinInlineAnnotator::clampSelectionAfterExternalChange(size_t elementCount) noexcept {
    if (m_selectedIndex >= static_cast<int>(elementCount)) {
        m_selectedIndex = -1;
    }
    if (m_editingTextIndex >= static_cast<int>(elementCount)) {
        m_editingTextIndex = -1;
        m_editingTextWasNew = false;
    }
}

PinInlineMouseOutcome PinInlineAnnotator::executeToolbarCommand(
    int cmdId,
    std::vector<MarkupElement>& elements,
    bool& wantUndo,
    bool& wantRedo) {
    PinInlineMouseOutcome out{};
    wantUndo = false;
    wantRedo = false;
    if (!m_active) return out;

    if (cmdId >= PinInlineCmd::kToolSelectMove && cmdId <= PinInlineCmd::kToolNumber) {
        out.handled = true;
        if (commitActiveTextIfNeeded(elements, /*removeIfEmpty=*/true)) {
            out.elementsChanged = true;
        }
        m_tool = static_cast<PinInlineTool>(cmdId - PinInlineCmd::kToolSelectMove);
        m_isDrawing = false;
        m_isMovingElement = false;
        out.syncIme = true;
        out.needRedraw = true;
        return out;
    }

    if (cmdId >= PinInlineCmd::kColorBase &&
        cmdId < PinInlineCmd::kColorBase + static_cast<int>(kPaletteSize)) {
        out.handled = true;
        m_colorIndex = cmdId - PinInlineCmd::kColorBase;
        const MarkupColor chosen = palette()[static_cast<size_t>(m_colorIndex)];
        const int targetIdx = (m_editingTextIndex >= 0) ? m_editingTextIndex : m_selectedIndex;
        if (targetIdx >= 0 && targetIdx < static_cast<int>(elements.size())) {
            out.pushUndoBeforeChange = true;
            auto& el = elements[static_cast<size_t>(targetIdx)];
            if (el.tool == MarkupTool::Text && el.textBoxBorder) {
                el.textBoxBorderColor = chosen;
            } else if (el.tool == MarkupTool::Highlight) {
                el.color = chosen;
                el.color.a = 110;
            } else {
                el.color = chosen;
            }
            out.elementsChanged = true;
        }
        out.needRedraw = true;
        return out;
    }

    if (cmdId == PinInlineCmd::kCycleThickness) {
        out.handled = true;
        size_t nextIdx = 0;
        for (size_t i = 0; i < kThicknessSteps.size(); ++i) {
            if (kThicknessSteps[i] > m_thickness + 0.25f) {
                nextIdx = i;
                break;
            }
        }
        m_thickness = kThicknessSteps[nextIdx];
        if (m_selectedIndex >= 0 && m_selectedIndex < static_cast<int>(elements.size())) {
            auto& el = elements[static_cast<size_t>(m_selectedIndex)];
            if (el.tool != MarkupTool::Text && el.tool != MarkupTool::Number) {
                out.pushUndoBeforeChange = true;
                el.thickness = (el.tool == MarkupTool::Highlight) ? (std::max)(14.0f, m_thickness * 3.5f) : m_thickness;
                out.elementsChanged = true;
            }
        }
        out.needRedraw = true;
        return out;
    }

    if (cmdId == PinInlineCmd::kUndo) {
        out.handled = true;
        (void)commitActiveTextIfNeeded(elements, /*removeIfEmpty=*/true);
        wantUndo = true;
        out.syncIme = true;
        out.needRedraw = true;
        return out;
    }

    if (cmdId == PinInlineCmd::kRedo) {
        out.handled = true;
        (void)commitActiveTextIfNeeded(elements, /*removeIfEmpty=*/true);
        wantRedo = true;
        out.syncIme = true;
        out.needRedraw = true;
        return out;
    }

    if (cmdId == PinInlineCmd::kOpenFullOverlay) {
        out.handled = true;
        (void)commitActiveTextIfNeeded(elements, /*removeIfEmpty=*/true);
        out.openFullOverlay = true;
        out.syncIme = true;
        return out;
    }

    if (cmdId == PinInlineCmd::kDone) {
        out.handled = true;
        out.finishAndCommit = true;
        out.syncIme = true;
        return out;
    }

    if (cmdId == PinInlineCmd::kCancel) {
        out.handled = true;
        out.finishAndCancel = true;
        out.syncIme = true;
        return out;
    }

    return out;
}

PinInlineMouseOutcome PinInlineAnnotator::handleMouseDown(
    POINT clientPt,
    int clientW, int clientH,
    int imgW, int imgH,
    bool altHeld,
    bool shiftHeld,
    std::vector<MarkupElement>& elements) {
    (void)shiftHeld;
    PinInlineMouseOutcome out{};
    if (!m_active) return out;
    out.handled = true;

    // Alt + 左键：任何工具下都允许直接拖移贴图位置给背后窗口让路
    if (altHeld) {
        out.allowPinWindowDrag = true;
        out.handled = false;
        return out;
    }

    const cv::Point imgPt = clientToImage(clientPt, clientW, clientH, imgW, imgH);

    // 若正在原地输入文字，先判断点击位置是否落在当前文本框内；落外部则提交并继续按新点击路由
    if (m_editingTextIndex >= 0 && m_editingTextIndex < static_cast<int>(elements.size())) {
        const cv::Rect tr = elementImageRect(elements[static_cast<size_t>(m_editingTextIndex)], imgW, imgH);
        if (imgPt.x >= tr.x && imgPt.x <= tr.x + tr.width &&
            imgPt.y >= tr.y && imgPt.y <= tr.y + tr.height) {
            m_selectedIndex = m_editingTextIndex;
            m_isMovingElement = true;
            m_movePushedUndo = false;
            m_moveLastImgPt = imgPt;
            out.startCapture = true;
            out.needRedraw = true;
            return out;
        }
        if (commitActiveTextIfNeeded(elements, /*removeIfEmpty=*/true)) {
            out.elementsChanged = true;
        }
        out.syncIme = true;
    }

    // 选择/移动模式：命中已有矢量可拖动平移，点空白区域直接拖移整个贴图窗口
    if (m_tool == PinInlineTool::SelectMove) {
        const int hit = hitTestElement(elements, imgPt, imgW, imgH);
        m_selectedIndex = hit;
        if (hit >= 0) {
            m_isMovingElement = true;
            m_movePushedUndo = false;
            m_moveLastImgPt = imgPt;
            out.startCapture = true;
            out.needRedraw = true;
            return out;
        }
        out.allowPinWindowDrag = true;
        out.handled = false;
        out.needRedraw = true;
        return out;
    }

    // 序号徽章：单击即落点并递增
    if (m_tool == PinInlineTool::Number) {
        out.pushUndoBeforeChange = true;
        MarkupElement el = makeTemplateElement(MarkupTool::Number, imgPt, imgW, imgH);
        el.numberValue = computeNextNumber(elements);
        el.numberShape = NumberBadgeShape::Circle;
        el.numberFormat = NumberFormat::Arabic;
        el.numberSizeScale = 1.0f;
        elements.push_back(std::move(el));
        m_selectedIndex = static_cast<int>(elements.size()) - 1;
        out.elementsChanged = true;
        out.needRedraw = true;
        return out;
    }

    // 文字标注：单击即原地进入实时输入态（复用 PinWindow 的 WindowImeGuard 支持中文 IME）
    if (m_tool == PinInlineTool::Text) {
        out.pushUndoBeforeChange = true;
        MarkupElement el = makeTemplateElement(MarkupTool::Text, imgPt, imgW, imgH);
        elements.push_back(std::move(el));
        m_editingTextIndex = static_cast<int>(elements.size()) - 1;
        m_selectedIndex = m_editingTextIndex;
        m_editingTextWasNew = true;
        out.elementsChanged = true;
        out.syncIme = true;
        out.needRedraw = true;
        return out;
    }

    // 几何图形 / 画笔 / 荧光笔 / 马赛克：启动 120FPS 橡皮筋草稿绘制
    MarkupTool mt = MarkupTool::Rectangle;
    switch (m_tool) {
        case PinInlineTool::Rectangle: mt = MarkupTool::Rectangle; break;
        case PinInlineTool::Ellipse:   mt = MarkupTool::Ellipse; break;
        case PinInlineTool::Arrow:     mt = MarkupTool::Arrow; break;
        case PinInlineTool::Line:      mt = MarkupTool::Line; break;
        case PinInlineTool::Pen:       mt = MarkupTool::Pen; break;
        case PinInlineTool::Highlight: mt = MarkupTool::Highlight; break;
        case PinInlineTool::Mosaic:    mt = MarkupTool::Mosaic; break;
        default: mt = MarkupTool::Rectangle; break;
    }
    m_draft = makeTemplateElement(mt, imgPt, imgW, imgH);
    m_isDrawing = true;
    m_selectedIndex = -1;
    out.startCapture = true;
    out.needRedraw = true;
    return out;
}

PinInlineMouseOutcome PinInlineAnnotator::handleMouseMove(
    POINT clientPt,
    int clientW, int clientH,
    int imgW, int imgH,
    bool leftDown,
    bool shiftHeld,
    std::vector<MarkupElement>& elements) {
    PinInlineMouseOutcome out{};
    if (!m_active) return out;

    if (!m_isDrawing && !m_isMovingElement) {
        return out;
    }

    out.handled = true;
    if (!leftDown) {
        return handleMouseUp(clientPt, clientW, clientH, imgW, imgH, elements);
    }

    const cv::Point imgPt = clientToImage(clientPt, clientW, clientH, imgW, imgH);

    if (m_isMovingElement && m_selectedIndex >= 0 && m_selectedIndex < static_cast<int>(elements.size())) {
        const int dx = imgPt.x - m_moveLastImgPt.x;
        const int dy = imgPt.y - m_moveLastImgPt.y;
        if (dx != 0 || dy != 0) {
            if (!m_movePushedUndo) {
                out.pushUndoBeforeChange = true;
                m_movePushedUndo = true;
            }
            elements[static_cast<size_t>(m_selectedIndex)].moveBy(dx, dy);
            m_moveLastImgPt = imgPt;
            out.elementsChanged = true;
            out.needRedraw = true;
        }
        return out;
    }

    if (m_isDrawing) {
        if (m_draft.tool == MarkupTool::Pen) {
            if (m_draft.penPoints.empty() ||
                std::hypot(static_cast<double>(imgPt.x - m_draft.penPoints.back().x),
                           static_cast<double>(imgPt.y - m_draft.penPoints.back().y)) >= 2.0) {
                m_draft.penPoints.push_back(imgPt);
                m_draft.endPt = imgPt;
                out.needRedraw = true;
            }
        } else {
            cv::Point endPt = imgPt;
            if (shiftHeld) {
                const bool isShape = (m_draft.tool == MarkupTool::Rectangle ||
                                      m_draft.tool == MarkupTool::Ellipse ||
                                      m_draft.tool == MarkupTool::Mosaic);
                constrainLineOrShapeEnd(m_draft.startPt, endPt, isShape);
            }
            m_draft.endPt = endPt;
            out.needRedraw = true;
        }
    }
    return out;
}

PinInlineMouseOutcome PinInlineAnnotator::handleMouseUp(
    POINT clientPt,
    int clientW, int clientH,
    int imgW, int imgH,
    std::vector<MarkupElement>& elements) {
    PinInlineMouseOutcome out{};
    if (!m_active) return out;

    if (m_isMovingElement) {
        m_isMovingElement = false;
        m_movePushedUndo = false;
        out.handled = true;
        out.releaseCapture = true;
        out.needRedraw = true;
        return out;
    }

    if (!m_isDrawing) return out;

    out.handled = true;
    out.releaseCapture = true;
    m_isDrawing = false;

    const cv::Point imgPt = clientToImage(clientPt, clientW, clientH, imgW, imgH);
    if (m_draft.tool == MarkupTool::Pen) {
        if (m_draft.penPoints.size() < 2) {
            m_draft.penPoints.push_back({imgPt.x + 1, imgPt.y + 1});
        }
        out.pushUndoBeforeChange = true;
        elements.push_back(m_draft);
        m_selectedIndex = static_cast<int>(elements.size()) - 1;
        out.elementsChanged = true;
        out.needRedraw = true;
        return out;
    }

    m_draft.endPt = imgPt;
    const int dx = std::abs(m_draft.endPt.x - m_draft.startPt.x);
    const int dy = std::abs(m_draft.endPt.y - m_draft.startPt.y);
    if (dx >= 3 || dy >= 3) {
        out.pushUndoBeforeChange = true;
        elements.push_back(m_draft);
        m_selectedIndex = static_cast<int>(elements.size()) - 1;
        out.elementsChanged = true;
    }
    out.needRedraw = true;
    return out;
}

PinInlineMouseOutcome PinInlineAnnotator::handleKeyDown(
    WPARAM vk,
    bool ctrl, bool shift, bool alt,
    std::vector<MarkupElement>& elements,
    bool& wantUndo,
    bool& wantRedo) {
    PinInlineMouseOutcome out{};
    wantUndo = false;
    wantRedo = false;
    if (!m_active) return out;

    // 1. 正在输入文字时的专用键盘处理
    if (m_editingTextIndex >= 0 && m_editingTextIndex < static_cast<int>(elements.size())) {
        auto& el = elements[static_cast<size_t>(m_editingTextIndex)];
        if (vk == VK_ESCAPE) {
            out.handled = true;
            if (commitActiveTextIfNeeded(elements, /*removeIfEmpty=*/true)) {
                out.elementsChanged = true;
            }
            out.syncIme = true;
            out.needRedraw = true;
            return out;
        }
        if (vk == VK_RETURN) {
            out.handled = true;
            if (shift) {
                el.text.push_back('\n');
                out.elementsChanged = true;
                out.needRedraw = true;
            } else {
                if (commitActiveTextIfNeeded(elements, /*removeIfEmpty=*/true)) {
                    out.elementsChanged = true;
                }
                out.syncIme = true;
                out.needRedraw = true;
            }
            return out;
        }
        if (vk == VK_BACK) {
            out.handled = true;
            if (!el.text.empty()) {
                popLastUtf8Codepoint(el.text);
                out.elementsChanged = true;
                out.needRedraw = true;
            }
            return out;
        }
        // 文字编辑态放行常规字符与 IME，由 WM_CHAR 接收
        return out;
    }

    // 2. 通用编辑快捷键
    if (ctrl && !alt && (vk == 'Z' || vk == 'z')) {
        out.handled = true;
        if (shift) wantRedo = true;
        else wantUndo = true;
        out.needRedraw = true;
        return out;
    }
    if (ctrl && !alt && !shift && (vk == 'Y' || vk == 'y')) {
        out.handled = true;
        wantRedo = true;
        out.needRedraw = true;
        return out;
    }
    if (!ctrl && !alt && (vk == VK_DELETE || vk == VK_BACK)) {
        if (m_selectedIndex >= 0 && m_selectedIndex < static_cast<int>(elements.size())) {
            out.handled = true;
            out.pushUndoBeforeChange = true;
            elements.erase(elements.begin() + m_selectedIndex);
            m_selectedIndex = -1;
            out.elementsChanged = true;
            out.needRedraw = true;
            return out;
        }
    }
    if (!ctrl && !alt && !shift && (vk == VK_RETURN || vk == 'E')) {
        out.handled = true;
        out.finishAndCommit = true;
        out.syncIme = true;
        return out;
    }
    if (!ctrl && !alt && !shift && vk == VK_ESCAPE) {
        out.handled = true;
        out.finishAndCancel = true;
        out.syncIme = true;
        return out;
    }
    if (!ctrl && !alt && !shift) {
        if (vk == 'V') { m_tool = PinInlineTool::SelectMove; out.handled = true; out.needRedraw = true; return out; }
        if (vk >= '1' && vk <= '9') {
            m_tool = static_cast<PinInlineTool>(static_cast<int>(vk - '0'));
            out.handled = true;
            out.needRedraw = true;
            return out;
        }
    }
    return out;
}

PinInlineMouseOutcome PinInlineAnnotator::handleChar(
    wchar_t ch,
    std::vector<MarkupElement>& elements) {
    PinInlineMouseOutcome out{};
    if (!m_active || m_editingTextIndex < 0 || m_editingTextIndex >= static_cast<int>(elements.size())) {
        return out;
    }
    if (ch < 0x20 && ch != L'\t') {
        return out;
    }
    std::wstring ws(1, ch);
    const std::string utf8 = tools3000::core::WinUtils::wstringToUtf8(ws);
    if (!utf8.empty()) {
        elements[static_cast<size_t>(m_editingTextIndex)].text += utf8;
        out.handled = true;
        out.elementsChanged = true;
        out.needRedraw = true;
    }
    return out;
}

std::vector<PinFloatingBarItem> PinInlineAnnotator::buildFloatingBarItems(
    bool isZh,
    bool canUndo,
    bool canRedo) const {
    std::vector<PinFloatingBarItem> items;
    items.reserve(24);

    auto pushTool = [&](int cmdId, CaptureIconId icon, const wchar_t* zhTip, const wchar_t* enTip, PinInlineTool tool) {
        PinFloatingBarItem it{};
        it.commandId = cmdId;
        it.icon = icon;
        it.hasIcon = true;
        it.tooltip = core::trWCstrFor(isZh, zhTip, enTip);
        it.isActive = (m_tool == tool);
        items.push_back(std::move(it));
    };
    auto pushDivider = [&]() {
        PinFloatingBarItem d{};
        d.isDivider = true;
        items.push_back(std::move(d));
    };

    // 1. 移动贴图/选择矢量 + 9 大标注工具
    pushTool(PinInlineCmd::kToolSelectMove, CaptureIconId::PropBorderFrame,
             L"选择矢量 / 拖动贴图移动 (V · 或按住 Alt 拖动贴图)",
             L"Select / Move Pin (V · or Alt+Drag anywhere)", PinInlineTool::SelectMove);
    pushTool(PinInlineCmd::kToolRect, CaptureIconId::ToolRectangle,
             L"矩形标注 (1)", L"Rectangle (1)", PinInlineTool::Rectangle);
    pushTool(PinInlineCmd::kToolEllipse, CaptureIconId::ToolEllipse,
             L"椭圆标注 (2)", L"Ellipse (2)", PinInlineTool::Ellipse);
    pushTool(PinInlineCmd::kToolArrow, CaptureIconId::ToolArrow,
             L"箭头标注 (3)", L"Arrow (3)", PinInlineTool::Arrow);
    pushTool(PinInlineCmd::kToolLine, CaptureIconId::ToolLine,
             L"直线标注 (4)", L"Line (4)", PinInlineTool::Line);
    pushTool(PinInlineCmd::kToolPen, CaptureIconId::ToolPen,
             L"画笔涂鸦 (5)", L"Pen (5)", PinInlineTool::Pen);
    pushTool(PinInlineCmd::kToolHighlight, CaptureIconId::ToolHighlight,
             L"荧光笔高亮 (6)", L"Highlighter (6)", PinInlineTool::Highlight);
    pushTool(PinInlineCmd::kToolMosaic, CaptureIconId::ToolMosaic,
             L"马赛克遮挡 (7)", L"Mosaic (7)", PinInlineTool::Mosaic);
    pushTool(PinInlineCmd::kToolText, CaptureIconId::ToolText,
             L"文字标注 (8 · 高反差默认)", L"Text (8)", PinInlineTool::Text);
    pushTool(PinInlineCmd::kToolNumber, CaptureIconId::ToolNumber,
             L"序号标记 (9)", L"Step Number (9)", PinInlineTool::Number);

    pushDivider();

    // 2. 5 色圆点 + 线宽快切
    const auto& pal = palette();
    for (size_t i = 0; i < pal.size(); ++i) {
        PinFloatingBarItem dot{};
        dot.commandId = PinInlineCmd::kColorBase + static_cast<int>(i);
        dot.hasIcon = false;
        dot.isColorDot = true;
        dot.isActive = (static_cast<int>(i) == m_colorIndex);
        dot.dotColor = toD2DColor(pal[i], 1.0f);
        items.push_back(std::move(dot));
    }
    {
        PinFloatingBarItem thick{};
        thick.commandId = PinInlineCmd::kCycleThickness;
        thick.hasIcon = false;
        thick.label = std::format(L"{}px", static_cast<int>(std::lround(m_thickness)));
        thick.fixedWidthDip = 34.0f;
        thick.tooltip = core::trWCstrFor(isZh, L"切换画笔粗细 (2 / 4 / 7 px)", L"Cycle stroke width (2 / 4 / 7 px)");
        items.push_back(std::move(thick));
    }

    pushDivider();

    // 3. 撤销/重做 + 高级全屏工作台 + 完成/取消
    if (canUndo) {
        PinFloatingBarItem u{};
        u.commandId = PinInlineCmd::kUndo;
        u.icon = CaptureIconId::ActionUndo;
        u.tooltip = core::trWCstrFor(isZh, L"撤销 (Ctrl+Z)", L"Undo (Ctrl+Z)");
        items.push_back(std::move(u));
    }
    if (canRedo) {
        PinFloatingBarItem r{};
        r.commandId = PinInlineCmd::kRedo;
        r.icon = CaptureIconId::ActionRedo;
        r.tooltip = core::trWCstrFor(isZh, L"重做 (Ctrl+Y)", L"Redo (Ctrl+Y)");
        items.push_back(std::move(r));
    }
    {
        PinFloatingBarItem full{};
        full.commandId = PinInlineCmd::kOpenFullOverlay;
        full.icon = CaptureIconId::PropAspectRatio;
        full.tooltip = core::trWCstrFor(isZh, L"进入全功能高级标注（裁剪/放大镜/聚光灯）", L"Open full annotation studio (crop/loupe/spotlight)");
        items.push_back(std::move(full));
    }
    {
        PinFloatingBarItem ok{};
        ok.commandId = PinInlineCmd::kDone;
        ok.icon = CaptureIconId::ActionConfirm;
        ok.isPrimary = true;
        ok.tooltip = core::trWCstrFor(isZh, L"完成二次标注 (Enter / E)", L"Finish annotation (Enter / E)");
        items.push_back(std::move(ok));
    }
    {
        PinFloatingBarItem cancel{};
        cancel.commandId = PinInlineCmd::kCancel;
        cancel.icon = CaptureIconId::ActionCancel;
        cancel.isDanger = true;
        cancel.tooltip = core::trWCstrFor(isZh, L"取消并恢复原样 (Esc)", L"Cancel and restore (Esc)");
        items.push_back(std::move(cancel));
    }

    return items;
}

void PinInlineAnnotator::renderOverlay(
    ID2D1RenderTarget* rt,
    IDWriteFactory* dwFactory,
    const std::vector<MarkupElement>& elements,
    float clientW, float clientH,
    int imgW, int imgH,
    float dpiScale) const {
    (void)dwFactory;
    if (!m_active || !rt || imgW <= 0 || imgH <= 0) return;

    const float scaleAvg = ((clientW / static_cast<float>(imgW)) + (clientH / static_cast<float>(imgH))) * 0.5f;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> br;
    if (FAILED(rt->CreateSolidColorBrush(D2D1::ColorF(0.23f, 0.51f, 0.96f, 0.92f), br.GetAddressOf())) || !br) {
        return;
    }

    // 1. 选中矢量高亮框（方便移动/换色/Delete删除）
    if (m_selectedIndex >= 0 && m_selectedIndex < static_cast<int>(elements.size())) {
        const D2D1_RECT_F sb = elementClientBounds(
            elements[static_cast<size_t>(m_selectedIndex)], clientW, clientH, imgW, imgH);
        br->SetColor(D2D1::ColorF(0.23f, 0.51f, 0.96f, 0.92f));
        rt->DrawRoundedRectangle(D2D1::RoundedRect(sb, 4.0f * dpiScale, 4.0f * dpiScale), br.Get(), 1.5f * dpiScale);

        // 若正在原地输入文字，在右侧绘制闪烁输入提示标线
        if (m_editingTextIndex == m_selectedIndex && ((GetTickCount() / 520) % 2 == 0)) {
            const float cx = (std::min)(sb.right - 5.0f * dpiScale, sb.left + 8.0f * dpiScale + static_cast<float>(elements[static_cast<size_t>(m_selectedIndex)].text.size()) * 2.0f);
            const float caretX = (elements[static_cast<size_t>(m_selectedIndex)].text.empty())
                ? (sb.left + 8.0f * dpiScale)
                : (sb.right - 6.0f * dpiScale);
            (void)cx;
            br->SetColor(D2D1::ColorF(0.12f, 0.45f, 0.95f, 0.96f));
            rt->DrawLine(D2D1::Point2F(caretX, sb.top + 5.0f * dpiScale),
                         D2D1::Point2F(caretX, sb.bottom - 5.0f * dpiScale),
                         br.Get(), 2.0f * dpiScale);
        }
    }

    // 2. 正在拖拽绘制中的 120FPS 实时橡皮筋预览
    if (m_isDrawing) {
        const float sw = (std::max)(1.5f, m_draft.thickness * scaleAvg);
        const D2D1_POINT_2F p1 = imageToClient(m_draft.startPt, clientW, clientH, imgW, imgH);
        const D2D1_POINT_2F p2 = imageToClient(m_draft.endPt, clientW, clientH, imgW, imgH);
        const D2D1_RECT_F rc = D2D1::RectF(
            (std::min)(p1.x, p2.x), (std::min)(p1.y, p2.y),
            (std::max)(p1.x, p2.x), (std::max)(p1.y, p2.y));

        switch (m_draft.tool) {
            case MarkupTool::Rectangle:
                br->SetColor(toD2DColor(m_draft.color, 0.95f));
                rt->DrawRectangle(rc, br.Get(), sw);
                break;
            case MarkupTool::Ellipse:
                br->SetColor(toD2DColor(m_draft.color, 0.95f));
                rt->DrawEllipse(
                    D2D1::Ellipse(
                        D2D1::Point2F((rc.left + rc.right) * 0.5f, (rc.top + rc.bottom) * 0.5f),
                        (rc.right - rc.left) * 0.5f, (rc.bottom - rc.top) * 0.5f),
                    br.Get(), sw);
                break;
            case MarkupTool::Line:
                br->SetColor(toD2DColor(m_draft.color, 0.95f));
                rt->DrawLine(p1, p2, br.Get(), sw);
                break;
            case MarkupTool::Arrow:
                br->SetColor(toD2DColor(m_draft.color, 0.95f));
                drawArrowPreviewD2D(rt, br.Get(), p1, p2, sw);
                break;
            case MarkupTool::Highlight:
                br->SetColor(toD2DColor(m_draft.color, 0.42f));
                rt->DrawLine(p1, p2, br.Get(), (std::max)(8.0f, m_draft.thickness * scaleAvg));
                break;
            case MarkupTool::Mosaic:
                br->SetColor(D2D1::ColorF(0.12f, 0.14f, 0.18f, 0.35f));
                rt->FillRectangle(rc, br.Get());
                br->SetColor(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.85f));
                rt->DrawRectangle(rc, br.Get(), 1.5f * dpiScale);
                break;
            case MarkupTool::Pen:
                if (m_draft.penPoints.size() >= 2) {
                    br->SetColor(toD2DColor(m_draft.color, 0.95f));
                    for (size_t i = 1; i < m_draft.penPoints.size(); ++i) {
                        rt->DrawLine(
                            imageToClient(m_draft.penPoints[i - 1], clientW, clientH, imgW, imgH),
                            imageToClient(m_draft.penPoints[i], clientW, clientH, imgW, imgH),
                            br.Get(), sw);
                    }
                }
                break;
            default:
                break;
        }
    }
}

bool PinInlineAnnotator::getEditingTextClientRect(
    const std::vector<MarkupElement>& elements,
    float clientW, float clientH,
    int imgW, int imgH,
    D2D1_RECT_F& outRect) const noexcept {
    if (!m_active || m_editingTextIndex < 0 || m_editingTextIndex >= static_cast<int>(elements.size())) {
        return false;
    }
    outRect = elementClientBounds(elements[static_cast<size_t>(m_editingTextIndex)], clientW, clientH, imgW, imgH);
    return true;
}

}  // namespace tools3000::capture
