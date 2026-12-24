// ─────────────────────────────────────────────────────────────────────────────
// ScreenAnnotatorTextRenderer.cpp — 屏幕画布文本备注矢量描边渲染、内联编辑与动态 IME
// ─────────────────────────────────────────────────────────────────────────────

#include "ui/ScreenAnnotatorOverlay.h"

#include "core/events/EventBus.h"
#include "core/i18n/UiI18n.h"
#include "core/logger/Logger.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/WinUtils.h"

#include <imm.h>

#include <algorithm>
#include <cmath>
#include <cstring>

namespace tools3000::ui {

namespace {

inline D2D1_COLOR_F toD2dColorF(const AnnotatorColorF& c) noexcept {
    return D2D1::ColorF(c.r, c.g, c.b, c.a);
}

inline D2D1_COLOR_F rgbaColor(uint8_t r, uint8_t g, uint8_t b, float a = 1.0f) noexcept {
    return D2D1::ColorF(static_cast<float>(r) / 255.0f,
                        static_cast<float>(g) / 255.0f,
                        static_cast<float>(b) / 255.0f,
                        std::clamp(a, 0.0f, 1.0f));
}

inline bool isCtrlPressedNow() noexcept { return (GetKeyState(VK_CONTROL) & 0x8000) != 0; }
inline bool isShiftPressedNow() noexcept { return (GetKeyState(VK_SHIFT) & 0x8000) != 0; }

bool readClipboardUnicodeText(HWND owner, std::wstring& outText) {
    outText.clear();
    tools3000::core::ScopedClipboardSession clipSession;
    if (!clipSession.open(owner, 4, 5)) return false;
    bool ok = false;
    if (HANDLE hData = GetClipboardData(CF_UNICODETEXT)) {
        if (const auto* raw = static_cast<const wchar_t*>(GlobalLock(hData))) {
            outText.assign(raw);
            GlobalUnlock(hData);
            ok = true;
        }
    }
    return ok;
}

bool writeClipboardUnicodeText(HWND owner, const std::wstring& text) {
    tools3000::core::ScopedClipboardSession clipSession;
    if (!clipSession.open(owner, 6, 8)) return false;
    EmptyClipboard();
    const size_t bytes = (text.size() + 1) * sizeof(wchar_t);
    HGLOBAL hMem = GlobalAlloc(GMEM_MOVEABLE, bytes);
    if (!hMem) {
        return false;
    }
    if (auto* dst = static_cast<wchar_t*>(GlobalLock(hMem))) {
        std::memcpy(dst, text.c_str(), bytes);
        GlobalUnlock(hMem);
    }
    if (!SetClipboardData(CF_UNICODETEXT, hMem)) {
        GlobalFree(hMem);
        return false;
    }
    return true;
}

/// DirectWrite 自定义真矢量描边文本渲染器：
/// 利用 IDWriteFontFace::GetGlyphRunOutline 生成无损 D2D 路径几何，
/// 依次绘制 柔和微投影 -> 高反差圆润外描边 -> 饱满高饱和主色填充，
/// 彻底消除多偏移重影锯齿并在亮/暗屏与高分屏上保持出版级锐利度。
class OutlinedTextRenderer final : public IDWriteTextRenderer {
public:
    OutlinedTextRenderer(ID2D1RenderTarget* rt,
                         ID2D1Factory* factory,
                         ID2D1SolidColorBrush* brush,
                         ID2D1StrokeStyle* roundStrokeStyle,
                         const D2D1_COLOR_F& fillColor,
                         const D2D1_COLOR_F& outlineColor,
                         float outlineWidth,
                         float dpiScale,
                         bool highlightForErase) noexcept
        : m_rt(rt),
          m_factory(factory),
          m_brush(brush),
          m_roundStyle(roundStrokeStyle),
          m_fillColor(fillColor),
          m_outlineColor(outlineColor),
          m_outlineWidth(outlineWidth),
          m_dpiScale(dpiScale),
          m_highlightForErase(highlightForErase) {}

    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID riid, void** ppvObject) override {
        if (!ppvObject) return E_POINTER;
        if (riid == __uuidof(IUnknown) || riid == __uuidof(IDWritePixelSnapping) ||
            riid == __uuidof(IDWriteTextRenderer)) {
            *ppvObject = static_cast<IDWriteTextRenderer*>(this);
            AddRef();
            return S_OK;
        }
        *ppvObject = nullptr;
        return E_NOINTERFACE;
    }

    ULONG STDMETHODCALLTYPE AddRef() override { return ++m_refCount; }
    ULONG STDMETHODCALLTYPE Release() override {
        const ULONG n = --m_refCount;
        return n;
    }

    HRESULT STDMETHODCALLTYPE IsPixelSnappingDisabled(void*, BOOL* isDisabled) override {
        if (isDisabled) *isDisabled = FALSE;
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE GetCurrentTransform(void*, DWRITE_MATRIX* transform) override {
        if (!transform) return E_POINTER;
        D2D1_MATRIX_3X2_F m = D2D1::Matrix3x2F::Identity();
        if (m_rt) m_rt->GetTransform(&m);
        transform->m11 = m._11;
        transform->m12 = m._12;
        transform->m21 = m._21;
        transform->m22 = m._22;
        transform->dx = m._31;
        transform->dy = m._32;
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE GetPixelsPerDip(void*, FLOAT* pixelsPerDip) override {
        if (pixelsPerDip) *pixelsPerDip = 1.0f;
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE DrawGlyphRun(
        void*,
        FLOAT baselineOriginX,
        FLOAT baselineOriginY,
        DWRITE_MEASURING_MODE measuringMode,
        const DWRITE_GLYPH_RUN* glyphRun,
        const DWRITE_GLYPH_RUN_DESCRIPTION*,
        IUnknown*) override {
        if (!m_rt || !m_factory || !m_brush || !glyphRun || glyphRun->glyphCount == 0) {
            return S_OK;
        }

        Microsoft::WRL::ComPtr<ID2D1PathGeometry> pathGeo;
        Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
        bool outlined = false;
        if (glyphRun->fontFace &&
            SUCCEEDED(m_factory->CreatePathGeometry(pathGeo.GetAddressOf())) && pathGeo &&
            SUCCEEDED(pathGeo->Open(sink.GetAddressOf())) && sink) {
            const HRESULT hrOutline = glyphRun->fontFace->GetGlyphRunOutline(
                glyphRun->fontEmSize,
                glyphRun->glyphIndices,
                glyphRun->glyphAdvances,
                glyphRun->glyphOffsets,
                glyphRun->glyphCount,
                glyphRun->isSideways,
                (glyphRun->bidiLevel % 2) != 0,
                sink.Get());
            if (SUCCEEDED(hrOutline) && SUCCEEDED(sink->Close())) {
                outlined = true;
            }
        }

        if (!outlined) {
            // 特殊彩色符号或不可轮廓化字形安全回退：先绘微暗底影再绘正色
            m_brush->SetColor(rgbaColor(15, 23, 42, 0.72f));
            m_rt->DrawGlyphRun(D2D1::Point2F(baselineOriginX + 1.2f * m_dpiScale,
                                             baselineOriginY + 1.8f * m_dpiScale),
                               glyphRun, m_brush, measuringMode);
            m_brush->SetColor(m_fillColor);
            m_rt->DrawGlyphRun(D2D1::Point2F(baselineOriginX, baselineOriginY),
                               glyphRun, m_brush, measuringMode);
            return S_OK;
        }

        Microsoft::WRL::ComPtr<ID2D1TransformedGeometry> mainGeo;
        if (FAILED(m_factory->CreateTransformedGeometry(
                pathGeo.Get(),
                D2D1::Matrix3x2F::Translation(baselineOriginX, baselineOriginY),
                mainGeo.GetAddressOf())) || !mainGeo) {
            return S_OK;
        }

        if (m_highlightForErase) {
            m_brush->SetColor(D2D1::ColorF(1.0f, 0.25f, 0.25f, 0.45f));
            m_rt->DrawGeometry(mainGeo.Get(), m_brush, m_outlineWidth + 7.5f * m_dpiScale, m_roundStyle);
        }

        // Pass 1: 轻盈柔和微投影（赋予悬浮立体层次，不糊底面）
        Microsoft::WRL::ComPtr<ID2D1TransformedGeometry> shadowGeo;
        if (SUCCEEDED(m_factory->CreateTransformedGeometry(
                pathGeo.Get(),
                D2D1::Matrix3x2F::Translation(baselineOriginX + 1.1f * m_dpiScale,
                                              baselineOriginY + 2.2f * m_dpiScale),
                shadowGeo.GetAddressOf())) && shadowGeo) {
            m_brush->SetColor(rgbaColor(15, 23, 42, 0.36f));
            m_rt->DrawGeometry(shadowGeo.Get(), m_brush, m_outlineWidth + 1.2f * m_dpiScale, m_roundStyle);
            m_rt->FillGeometry(shadowGeo.Get(), m_brush);
        }

        // Pass 2: 高反差圆润真矢量外描边（先描后填，视觉描边厚度精准为 0.5 * outlineWidth）
        m_brush->SetColor(m_outlineColor);
        m_rt->DrawGeometry(mainGeo.Get(), m_brush, m_outlineWidth, m_roundStyle);

        // Pass 3: 饱满高饱和主色填充
        m_brush->SetColor(m_fillColor);
        m_rt->FillGeometry(mainGeo.Get(), m_brush);
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE DrawUnderline(
        void*,
        FLOAT baselineOriginX,
        FLOAT baselineOriginY,
        const DWRITE_UNDERLINE* underline,
        IUnknown*) override {
        if (!m_rt || !m_brush || !underline) return S_OK;
        const float y = baselineOriginY + underline->offset;
        const float h = (std::max)(1.6f * m_dpiScale, underline->thickness);
        const D2D1_RECT_F rc = D2D1::RectF(baselineOriginX, y, baselineOriginX + underline->width, y + h);
        m_brush->SetColor(rgbaColor(56, 189, 248, 0.92f));
        m_rt->FillRectangle(rc, m_brush);
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE DrawStrikethrough(
        void*, FLOAT, FLOAT, const DWRITE_STRIKETHROUGH*, IUnknown*) override {
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE DrawInlineObject(
        void*, FLOAT, FLOAT, IDWriteInlineObject*, BOOL, BOOL, IUnknown*) override {
        return S_OK;
    }

private:
    ULONG m_refCount = 1;
    ID2D1RenderTarget* m_rt = nullptr;
    ID2D1Factory* m_factory = nullptr;
    ID2D1SolidColorBrush* m_brush = nullptr;
    ID2D1StrokeStyle* m_roundStyle = nullptr;
    D2D1_COLOR_F m_fillColor{};
    D2D1_COLOR_F m_outlineColor{};
    float m_outlineWidth = 4.0f;
    float m_dpiScale = 1.0f;
    bool m_highlightForErase = false;
};

}  // namespace

// ─────────────────────────────────────────────────────────────────────────────
// DirectWrite 工厂与多屏 DPI 解析
// ─────────────────────────────────────────────────────────────────────────────

bool ScreenAnnotatorOverlay::ensureDWriteFactory() {
    if (m_dwriteFactory) return true;
    return SUCCEEDED(DWriteCreateFactory(
               DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory),
               reinterpret_cast<IUnknown**>(m_dwriteFactory.GetAddressOf()))) &&
           m_dwriteFactory != nullptr;
}

float ScreenAnnotatorOverlay::resolveCanvasDpiScaleAt(float canvasX, float canvasY) const noexcept {
    const POINT scrPt{
        m_canvasRect.x + static_cast<int>(std::lround(canvasX)),
        m_canvasRect.y + static_cast<int>(std::lround(canvasY))};
    HMONITOR mon = MonitorFromPoint(scrPt, MONITOR_DEFAULTTONEAREST);
    if (!mon) {
        return std::clamp(m_toolbarDpiScale, 0.75f, 4.0f);
    }
    return std::clamp(
        tools3000::core::WinUtils::getUiScaleForMonitor(mon),
        tools3000::core::dpi::MinUserUiScale,
        tools3000::core::dpi::MaxEffectiveUiScale);
}

Microsoft::WRL::ComPtr<IDWriteTextLayout> ScreenAnnotatorOverlay::buildTextLayout(
    const std::wstring& text, float scaledFontSize, float maxWidth) const {
    Microsoft::WRL::ComPtr<IDWriteTextLayout> layout;
    if (!m_dwriteFactory) return layout;

    const wchar_t* uiFont = tools3000::core::resolveInstalledUiFontFamily(m_dwriteFactory.Get());
    Microsoft::WRL::ComPtr<IDWriteTextFormat> fmt;
    if (FAILED(m_dwriteFactory->CreateTextFormat(
            uiFont, nullptr, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL, (std::max)(10.0f, scaledFontSize), L"zh-CN",
            fmt.GetAddressOf())) || !fmt) {
        return layout;
    }
    fmt->SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
    fmt->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
    fmt->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);

    const float clampedMaxW = (std::max)(160.0f, maxWidth);
    const std::wstring& content = text;
    (void)m_dwriteFactory->CreateTextLayout(
        content.c_str(), static_cast<UINT32>(content.size()), fmt.Get(),
        clampedMaxW, 4096.0f, layout.GetAddressOf());
    return layout;
}

AnnotatorRectF ScreenAnnotatorOverlay::measureTextBounds(
    const std::wstring& text, float originX, float originY, float fontSize) const {
    const float dpi = resolveCanvasDpiScaleAt(originX, originY);
    const float scaledSize = clampAnnotatorFontSize(fontSize) * dpi;
    const float maxW = (m_canvasSurfaceW > 0)
        ? (std::max)(220.0f * dpi, static_cast<float>(m_canvasSurfaceW) - originX - 24.0f * dpi)
        : 1200.0f * dpi;

    const float minW = (std::max)(24.0f * dpi, scaledSize * 0.9f);
    const float minH = (std::max)(24.0f * dpi, scaledSize * 1.32f);
    if (!m_dwriteFactory || text.empty()) {
        return AnnotatorRectF{originX, originY, originX + minW, originY + minH};
    }

    auto layout = buildTextLayout(text, scaledSize, maxW);
    if (!layout) {
        return AnnotatorRectF{originX, originY, originX + minW, originY + minH};
    }
    DWRITE_TEXT_METRICS tm{};
    if (FAILED(layout->GetMetrics(&tm))) {
        return AnnotatorRectF{originX, originY, originX + minW, originY + minH};
    }
    const float w = (std::max)(minW, tm.widthIncludingTrailingWhitespace + 4.0f * dpi);
    const float h = (std::max)(minH, tm.height + 2.0f * dpi);
    return AnnotatorRectF{originX, originY, originX + w, originY + h};
}

// ─────────────────────────────────────────────────────────────────────────────
// 定稿文本与编辑态微晶文本框渲染
// ─────────────────────────────────────────────────────────────────────────────

void ScreenAnnotatorOverlay::renderTextStroke(ID2D1RenderTarget* rt,
                                              ID2D1Factory* factory,
                                              ID2D1SolidColorBrush* brush,
                                              const AnnotatorStroke& stroke,
                                              bool highlightForErase,
                                              bool highlightHover) {
    if (!rt || !factory || !brush || stroke.points.empty() || stroke.text.empty()) return;
    if (!ensureDWriteFactory()) return;

    const float x = stroke.points[0].x;
    const float y = stroke.points[0].y;
    const float dpi = resolveCanvasDpiScaleAt(x, y);
    const float scaledSize = clampAnnotatorFontSize(stroke.fontSize) * dpi;
    const float maxW = (m_canvasSurfaceW > 0)
        ? (std::max)(220.0f * dpi, static_cast<float>(m_canvasSurfaceW) - x - 24.0f * dpi)
        : 1200.0f * dpi;

    const std::wstring wText = tools3000::core::WinUtils::utf8ToWstring(stroke.text);
    auto layout = buildTextLayout(wText, scaledSize, maxW);
    if (!layout) return;

    DWRITE_TEXT_METRICS tm{};
    const bool hasMetrics = SUCCEEDED(layout->GetMetrics(&tm));
    const float boxW = hasMetrics ? (std::max)(24.0f * dpi, tm.widthIncludingTrailingWhitespace) : (scaledSize * 2.0f);
    const float boxH = hasMetrics ? (std::max)(scaledSize * 1.25f, tm.height) : (scaledSize * 1.35f);

    if (highlightHover && !highlightForErase) {
        const float pad = 6.0f * dpi;
        const D2D1_RECT_F hoverRc = D2D1::RectF(x - pad, y - pad * 0.7f, x + boxW + pad, y + boxH + pad * 0.7f);
        brush->SetColor(rgbaColor(15, 23, 42, 0.22f));
        rt->FillRoundedRectangle(D2D1::RoundedRect(hoverRc, 7.0f * dpi, 7.0f * dpi), brush);
        brush->SetColor(rgbaColor(96, 165, 250, 0.85f));
        rt->DrawRoundedRectangle(D2D1::RoundedRect(hoverRc, 7.0f * dpi, 7.0f * dpi), brush, 1.3f * dpi, m_dashedStrokeStyle.Get());
    }

    const AnnotatorColorF outlineC = annotator_text::resolveHighContrastOutlineColor(stroke.color);
    const float outlineW = std::clamp(scaledSize * 0.165f, 3.0f * dpi, 8.0f * dpi);
    OutlinedTextRenderer renderer(
        rt, factory, brush, m_roundStrokeStyle.Get(),
        toD2dColorF(stroke.color), toD2dColorF(outlineC), outlineW, dpi, highlightForErase);
    (void)layout->Draw(nullptr, &renderer, x, y);
}

AnnotatorRectF ScreenAnnotatorOverlay::computeActiveTextEditorBoxRect() const {
    const float dpi = resolveCanvasDpiScaleAt(m_textOrigin.x, m_textOrigin.y);
    const auto snap = annotator_text::buildCompositionDisplay(
        m_textBuffer, m_textCaret, m_textSelAnchor, m_imeCompStr);
    const AnnotatorRectF measured = measureTextBounds(
        snap.displayText, m_textOrigin.x, m_textOrigin.y, m_activeFontSize);
    const float minEditW = 140.0f * dpi;
    const float padX = 10.0f * dpi;
    const float padY = 6.0f * dpi;
    return AnnotatorRectF{
        m_textOrigin.x - padX,
        m_textOrigin.y - padY,
        (std::max)(measured.right, m_textOrigin.x + minEditW) + padX,
        measured.bottom + padY};
}

AnnotatorPoint ScreenAnnotatorOverlay::computeActiveTextCaretCanvasPoint(float* outLineHeight) const {
    const float dpi = resolveCanvasDpiScaleAt(m_textOrigin.x, m_textOrigin.y);
    const float scaledSize = clampAnnotatorFontSize(m_activeFontSize) * dpi;
    const float fallbackLineH = scaledSize * 1.25f;
    if (outLineHeight) *outLineHeight = fallbackLineH;

    const auto snap = annotator_text::buildCompositionDisplay(
        m_textBuffer, m_textCaret, m_textSelAnchor, m_imeCompStr);
    if (!m_dwriteFactory || snap.displayText.empty()) {
        return AnnotatorPoint{m_textOrigin.x, m_textOrigin.y, 0.5f};
    }
    const float maxW = (m_canvasSurfaceW > 0)
        ? (std::max)(220.0f * dpi, static_cast<float>(m_canvasSurfaceW) - m_textOrigin.x - 24.0f * dpi)
        : 1200.0f * dpi;
    auto layout = buildTextLayout(snap.displayText, scaledSize, maxW);
    if (!layout) {
        return AnnotatorPoint{m_textOrigin.x, m_textOrigin.y, 0.5f};
    }

    FLOAT cx = 0.0f;
    FLOAT cy = 0.0f;
    DWRITE_HIT_TEST_METRICS htm{};
    const UINT32 pos = static_cast<UINT32>(snap.caretPos);
    if (SUCCEEDED(layout->HitTestTextPosition(pos, FALSE, &cx, &cy, &htm))) {
        if (outLineHeight && htm.height > 1.0f) {
            *outLineHeight = htm.height;
        }
        return AnnotatorPoint{m_textOrigin.x + cx, m_textOrigin.y + cy, 0.5f};
    }
    return AnnotatorPoint{m_textOrigin.x, m_textOrigin.y, 0.5f};
}

size_t ScreenAnnotatorOverlay::hitTestActiveTextCaret(float canvasX, float canvasY) const {
    if (!m_dwriteFactory || m_textBuffer.empty()) return 0;
    const float dpi = resolveCanvasDpiScaleAt(m_textOrigin.x, m_textOrigin.y);
    const float scaledSize = clampAnnotatorFontSize(m_activeFontSize) * dpi;
    const float maxW = (m_canvasSurfaceW > 0)
        ? (std::max)(220.0f * dpi, static_cast<float>(m_canvasSurfaceW) - m_textOrigin.x - 24.0f * dpi)
        : 1200.0f * dpi;
    auto layout = buildTextLayout(m_textBuffer, scaledSize, maxW);
    if (!layout) return m_textBuffer.size();

    BOOL isTrailing = FALSE;
    BOOL isInside = FALSE;
    DWRITE_HIT_TEST_METRICS htm{};
    if (FAILED(layout->HitTestPoint(canvasX - m_textOrigin.x, canvasY - m_textOrigin.y,
                                    &isTrailing, &isInside, &htm))) {
        return m_textBuffer.size();
    }
    size_t idx = static_cast<size_t>(htm.textPosition) + (isTrailing ? static_cast<size_t>(htm.length) : 0u);
    return annotator_text::clampIndex(m_textBuffer, idx);
}

void ScreenAnnotatorOverlay::renderActiveTextEditor(ID2D1RenderTarget* rt,
                                                    ID2D1Factory* factory,
                                                    ID2D1SolidColorBrush* brush) {
    if (!m_isEditingText || !rt || !factory || !brush || !ensureDWriteFactory()) return;

    const float dpi = resolveCanvasDpiScaleAt(m_textOrigin.x, m_textOrigin.y);
    const float scaledSize = clampAnnotatorFontSize(m_activeFontSize) * dpi;
    const float maxW = (m_canvasSurfaceW > 0)
        ? (std::max)(220.0f * dpi, static_cast<float>(m_canvasSurfaceW) - m_textOrigin.x - 24.0f * dpi)
        : 1200.0f * dpi;

    const auto snap = annotator_text::buildCompositionDisplay(
        m_textBuffer, m_textCaret, m_textSelAnchor, m_imeCompStr);
    auto layout = buildTextLayout(snap.displayText, scaledSize, maxW);
    if (layout && snap.compLength > 0) {
        const DWRITE_TEXT_RANGE compRange{
            static_cast<UINT32>(snap.compStart), static_cast<UINT32>(snap.compLength)};
        (void)layout->SetUnderline(TRUE, compRange);
    }

    const AnnotatorRectF box = computeActiveTextEditorBoxRect();
    const D2D1_RECT_F boxRc = D2D1::RectF(box.left, box.top, box.right, box.bottom);
    const float rad = 9.0f * dpi;

    // 1. 轻盈微晶暗透编辑底框 + 柔光虚线边框（不遮挡周围画布，清晰标明输入热区）
    brush->SetColor(rgbaColor(15, 23, 42, 0.34f));
    rt->FillRoundedRectangle(D2D1::RoundedRect(boxRc, rad, rad), brush);
    brush->SetColor(rgbaColor(96, 165, 250, 0.90f));
    rt->DrawRoundedRectangle(D2D1::RoundedRect(boxRc, rad, rad), brush, 1.35f * dpi, m_dashedStrokeStyle.Get());

    // 2. 选区高亮底块（非 IME 组合期间）
    if (layout && snap.compLength == 0 && annotator_text::hasSelection(m_textCaret, m_textSelAnchor)) {
        const auto sel = annotator_text::selectionRange(m_textBuffer, m_textCaret, m_textSelAnchor);
        UINT32 actualCount = 0;
        layout->HitTestTextRange(static_cast<UINT32>(sel.start), static_cast<UINT32>(sel.length()),
                                 m_textOrigin.x, m_textOrigin.y, nullptr, 0, &actualCount);
        if (actualCount > 0) {
            std::vector<DWRITE_HIT_TEST_METRICS> hts(actualCount);
            if (SUCCEEDED(layout->HitTestTextRange(
                    static_cast<UINT32>(sel.start), static_cast<UINT32>(sel.length()),
                    m_textOrigin.x, m_textOrigin.y, hts.data(), actualCount, &actualCount))) {
                brush->SetColor(rgbaColor(59, 130, 246, 0.42f));
                for (const auto& m : hts) {
                    const float w = (std::max)(4.0f * dpi, m.width);
                    rt->FillRoundedRectangle(
                        D2D1::RoundedRect(D2D1::RectF(m.left, m.top, m.left + w, m.top + m.height),
                                          3.0f * dpi, 3.0f * dpi),
                        brush);
                }
            }
        }
    }

    // 3. 实时渲染高反差矢量文字（空态显示柔和占位提示）
    if (snap.displayText.empty()) {
        const std::wstring placeholder = tools3000::core::UiI18n::trW(
            L"输入文本备注...", L"Type note...");
        if (auto phLayout = buildTextLayout(placeholder, scaledSize, maxW)) {
            brush->SetColor(rgbaColor(226, 232, 240, 0.56f));
            rt->DrawTextLayout(D2D1::Point2F(m_textOrigin.x, m_textOrigin.y),
                               phLayout.Get(), brush, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
        }
    } else if (layout) {
        const AnnotatorColorF fillC = resolveAnnotatorColor(m_activeColorHex, 1.0f);
        const AnnotatorColorF outlineC = annotator_text::resolveHighContrastOutlineColor(fillC);
        const float outlineW = std::clamp(scaledSize * 0.165f, 3.0f * dpi, 8.0f * dpi);
        OutlinedTextRenderer renderer(
            rt, factory, brush, m_roundStrokeStyle.Get(),
            toD2dColorF(fillC), toD2dColorF(outlineC), outlineW, dpi, false);
        (void)layout->Draw(nullptr, &renderer, m_textOrigin.x, m_textOrigin.y);
    }

    // 4. 530ms 节拍闪烁竖线光标（编辑操作后首周期强制常亮）
    const uint64_t elapsed = (GetTickCount64() >= m_textCaretBlinkTickMs)
        ? (GetTickCount64() - m_textCaretBlinkTickMs) : 0;
    const bool caretVisible = ((elapsed / kTextCaretBlinkIntervalMs) % 2) == 0;
    if (caretVisible) {
        float lineH = scaledSize * 1.25f;
        const AnnotatorPoint caretPt = computeActiveTextCaretCanvasPoint(&lineH);
        const float cx = caretPt.x;
        const float topY = caretPt.y + 1.0f * dpi;
        const float botY = caretPt.y + (std::max)(14.0f * dpi, lineH - 2.0f * dpi);
        brush->SetColor(rgbaColor(15, 23, 42, 0.78f));
        rt->DrawLine(D2D1::Point2F(cx, topY), D2D1::Point2F(cx, botY), brush, 3.6f * dpi, m_roundStrokeStyle.Get());
        brush->SetColor(rgbaColor(255, 255, 255, 0.98f));
        rt->DrawLine(D2D1::Point2F(cx, topY), D2D1::Point2F(cx, botY), brush, 1.85f * dpi, m_roundStrokeStyle.Get());
    }

    // 5. 右下角微晶操作提示胶囊（极轻量，自动避让底边）
    const wchar_t* uiFont = tools3000::core::resolveInstalledUiFontFamily(m_dwriteFactory.Get());
    Microsoft::WRL::ComPtr<IDWriteTextFormat> hintFmt;
    if (SUCCEEDED(m_dwriteFactory->CreateTextFormat(
            uiFont, nullptr, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL, 11.8f * dpi, L"zh-CN", hintFmt.GetAddressOf())) && hintFmt) {
        const std::wstring hintText = tools3000::core::UiI18n::trW(
            L"Enter 换行 · Ctrl+Enter 完成 · 滚轮调字号",
            L"Enter Newline · Ctrl+Enter Done · Scroll Size");
        Microsoft::WRL::ComPtr<IDWriteTextLayout> hintLayout;
        if (SUCCEEDED(m_dwriteFactory->CreateTextLayout(
                hintText.c_str(), static_cast<UINT32>(hintText.size()), hintFmt.Get(),
                600.0f * dpi, 32.0f * dpi, hintLayout.GetAddressOf())) && hintLayout) {
            DWRITE_TEXT_METRICS hm{};
            if (SUCCEEDED(hintLayout->GetMetrics(&hm))) {
                const float pillW = hm.widthIncludingTrailingWhitespace + 14.0f * dpi;
                const float pillH = (std::max)(20.0f * dpi, hm.height + 6.0f * dpi);
                float pillX = box.left;
                float pillY = box.bottom + 6.0f * dpi;
                if (m_canvasSurfaceH > 0 && pillY + pillH > static_cast<float>(m_canvasSurfaceH) - 8.0f * dpi) {
                    pillY = (std::max)(4.0f * dpi, box.top - pillH - 6.0f * dpi);
                }
                if (m_canvasSurfaceW > 0 && pillX + pillW > static_cast<float>(m_canvasSurfaceW) - 8.0f * dpi) {
                    pillX = (std::max)(4.0f * dpi, static_cast<float>(m_canvasSurfaceW) - pillW - 8.0f * dpi);
                }
                const D2D1_RECT_F pillRc = D2D1::RectF(pillX, pillY, pillX + pillW, pillY + pillH);
                brush->SetColor(rgbaColor(15, 23, 42, 0.84f));
                rt->FillRoundedRectangle(D2D1::RoundedRect(pillRc, 6.0f * dpi, 6.0f * dpi), brush);
                brush->SetColor(rgbaColor(255, 255, 255, 0.16f));
                rt->DrawRoundedRectangle(D2D1::RoundedRect(pillRc, 6.0f * dpi, 6.0f * dpi), brush, 1.0f * dpi);
                brush->SetColor(rgbaColor(226, 232, 240, 0.92f));
                rt->DrawTextLayout(D2D1::Point2F(pillX + 7.0f * dpi, pillY + (pillH - hm.height) * 0.5f),
                                   hintLayout.Get(), brush);
            }
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 文本备注内联编辑生命周期与动态 IME 门控
// ─────────────────────────────────────────────────────────────────────────────

void ScreenAnnotatorOverlay::syncTextImeState(bool force) {
    if (!m_canvasHwnd || !IsWindow(m_canvasHwnd)) return;
    m_imeGuard.sync(m_canvasHwnd, m_isEditingText, force);
}

void ScreenAnnotatorOverlay::syncTextImeWindowPosition() {
    if (!m_isEditingText || !m_canvasHwnd || !IsWindow(m_canvasHwnd)) return;
    HIMC hImc = ImmGetContext(m_canvasHwnd);
    if (!hImc) return;

    float lineH = 26.0f;
    const AnnotatorPoint caretPt = computeActiveTextCaretCanvasPoint(&lineH);
    const LONG x = static_cast<LONG>(std::lround(caretPt.x));
    const LONG y = static_cast<LONG>(std::lround(caretPt.y));
    const LONG bottomY = static_cast<LONG>(std::lround(caretPt.y + lineH + 4.0f));

    COMPOSITIONFORM cf{};
    cf.dwStyle = CFS_POINT;
    cf.ptCurrentPos = POINT{x, bottomY};
    ImmSetCompositionWindow(hImc, &cf);

    CANDIDATEFORM cand{};
    cand.dwIndex = 0;
    cand.dwStyle = CFS_EXCLUDE;
    cand.ptCurrentPos = POINT{x, bottomY};
    cand.rcArea = RECT{x, y, x + 2, bottomY};
    ImmSetCandidateWindow(hImc, &cand);

    ImmReleaseContext(m_canvasHwnd, hImc);
}

void ScreenAnnotatorOverlay::beginTextEditAt(float canvasX, float canvasY) {
    if (mode() != AnnotatorMode::Drawing) return;
    if (m_isEditingText) {
        commitActiveTextEdit(/*commit=*/true);
    }
    (void)ensureDWriteFactory();

    const float dpi = resolveCanvasDpiScaleAt(canvasX, canvasY);
    const float safeMaxX = (m_canvasSurfaceW > 0)
        ? (std::max)(12.0f * dpi, static_cast<float>(m_canvasSurfaceW) - 180.0f * dpi) : canvasX;
    const float safeMaxY = (m_canvasSurfaceH > 0)
        ? (std::max)(12.0f * dpi, static_cast<float>(m_canvasSurfaceH) - 64.0f * dpi) : canvasY;

    m_isEditingText = true;
    m_editingExistingTextId.reset();
    m_editingOriginalText = AnnotatorStroke{};
    m_textOrigin = AnnotatorPoint{
        std::clamp(canvasX, 12.0f * dpi, safeMaxX),
        std::clamp(canvasY - m_activeFontSize * dpi * 0.45f, 12.0f * dpi, safeMaxY),
        0.5f};
    m_textBuffer.clear();
    m_textCaret = 0;
    m_textSelAnchor = 0;
    m_imeCompStr.clear();
    m_isSelectingTextDrag = false;
    m_hoveredTextStrokeId.reset();
    m_textCaretBlinkTickMs = GetTickCount64();

    if (m_canvasHwnd && IsWindow(m_canvasHwnd)) {
        if (GetFocus() != m_canvasHwnd) SetFocus(m_canvasHwnd);
        syncTextImeState(/*force=*/true);
        syncTextImeWindowPosition();
        SetTimer(m_canvasHwnd, kTextCaretTimerId, kTextCaretBlinkIntervalMs, nullptr);
    }
    renderCanvas();
    redrawToolbarIfVisible();
}

void ScreenAnnotatorOverlay::beginReEditTextStroke(uint64_t strokeId, float clickX, float clickY) {
    if (mode() != AnnotatorMode::Drawing) return;
    if (m_isEditingText) {
        commitActiveTextEdit(/*commit=*/true);
    }

    std::optional<AnnotatorStroke> existing;
    {
        std::lock_guard lock(m_stateMutex);
        existing = m_document.findStrokeById(strokeId);
    }
    if (!existing || existing->tool != AnnotatorTool::Text || existing->points.empty()) return;

    (void)ensureDWriteFactory();
    m_isEditingText = true;
    m_editingExistingTextId = strokeId;
    m_editingOriginalText = *existing;
    m_textOrigin = existing->points[0];
    m_activeFontSize = clampAnnotatorFontSize(existing->fontSize);

    // 同步当前调色板颜色为被编辑文本的原色
    const auto toByte = [](float v) noexcept -> uint8_t {
        return static_cast<uint8_t>(std::clamp(static_cast<int>(std::lround(v * 255.0f)), 0, 255));
    };
    char hexBuf[16]{};
    std::snprintf(hexBuf, sizeof(hexBuf), "#%02X%02X%02X",
                  toByte(existing->color.r), toByte(existing->color.g), toByte(existing->color.b));
    m_activeColorHex = normalizeAnnotatorHexColor(hexBuf, m_activeColorHex);

    m_textBuffer = tools3000::core::WinUtils::utf8ToWstring(existing->text);
    const size_t hitIdx = hitTestActiveTextCaret(clickX, clickY);
    m_textCaret = hitIdx;
    m_textSelAnchor = hitIdx;
    m_imeCompStr.clear();
    m_isSelectingTextDrag = false;
    m_hoveredTextStrokeId.reset();
    m_textCaretBlinkTickMs = GetTickCount64();

    if (m_canvasHwnd && IsWindow(m_canvasHwnd)) {
        if (GetFocus() != m_canvasHwnd) SetFocus(m_canvasHwnd);
        syncTextImeState(/*force=*/true);
        syncTextImeWindowPosition();
        SetTimer(m_canvasHwnd, kTextCaretTimerId, kTextCaretBlinkIntervalMs, nullptr);
    }
    renderCanvas();
    redrawToolbarIfVisible();
}

void ScreenAnnotatorOverlay::commitActiveTextEdit(bool commit) {
    if (!m_isEditingText) return;

    if (m_canvasHwnd && IsWindow(m_canvasHwnd)) {
        KillTimer(m_canvasHwnd, kTextCaretTimerId);
    }
    if (m_isSelectingTextDrag && GetCapture() == m_canvasHwnd) {
        ReleaseCapture();
    }
    m_isSelectingTextDrag = false;

    const bool hadExisting = m_editingExistingTextId.has_value();
    const uint64_t existingId = hadExisting ? *m_editingExistingTextId : 0;
    const AnnotatorStroke origCopy = m_editingOriginalText;
    const std::wstring finalWText = m_textBuffer;
    const AnnotatorPoint origin = m_textOrigin;
    const float fontSize = clampAnnotatorFontSize(m_activeFontSize);
    const AnnotatorColorF color = resolveAnnotatorColor(m_activeColorHex, 1.0f);

    m_isEditingText = false;
    m_editingExistingTextId.reset();
    m_editingOriginalText = AnnotatorStroke{};
    m_textBuffer.clear();
    m_textCaret = 0;
    m_textSelAnchor = 0;
    m_imeCompStr.clear();
    syncTextImeState(/*force=*/true);

    bool docChanged = false;
    if (commit) {
        const bool isEmpty = annotator_text::isWhitespaceOnly(finalWText);
        if (hadExisting) {
            if (isEmpty) {
                std::lock_guard lock(m_stateMutex);
                docChanged = m_document.eraseStrokeById(existingId);
            } else {
                AnnotatorStroke updated = origCopy;
                updated.tool = AnnotatorTool::Text;
                updated.color = color;
                updated.fontSize = fontSize;
                updated.text = tools3000::core::WinUtils::wstringToUtf8(finalWText);
                const AnnotatorRectF b = measureTextBounds(finalWText, origin.x, origin.y, fontSize);
                updated.points = {origin, AnnotatorPoint{b.right, b.bottom, 0.5f}};
                const bool same = (updated.text == origCopy.text) &&
                                  (std::fabs(updated.fontSize - origCopy.fontSize) < 0.05f) &&
                                  (std::fabs(updated.color.r - origCopy.color.r) < 1e-3f) &&
                                  (std::fabs(updated.color.g - origCopy.color.g) < 1e-3f) &&
                                  (std::fabs(updated.color.b - origCopy.color.b) < 1e-3f);
                if (!same) {
                    std::lock_guard lock(m_stateMutex);
                    docChanged = m_document.updateStrokeById(existingId, std::move(updated));
                }
            }
        } else if (!isEmpty) {
            AnnotatorStroke created{};
            created.tool = AnnotatorTool::Text;
            created.color = color;
            created.fontSize = fontSize;
            created.text = tools3000::core::WinUtils::wstringToUtf8(finalWText);
            const AnnotatorRectF b = measureTextBounds(finalWText, origin.x, origin.y, fontSize);
            created.points = {origin, AnnotatorPoint{b.right, b.bottom, 0.5f}};
            std::lock_guard lock(m_stateMutex);
            (void)m_document.addStroke(std::move(created));
            docChanged = true;
        }
    }

    if (isActive()) {
        renderCanvas();
        redrawToolbarIfVisible();
    }
    if (docChanged) {
        broadcastStateChanged();
    }
}

void ScreenAnnotatorOverlay::setFontSize(float size) {
    m_activeFontSize = clampAnnotatorFontSize(size);
    if (m_isEditingText) {
        m_textCaretBlinkTickMs = GetTickCount64();
        syncTextImeWindowPosition();
    }
    renderCanvas();
    redrawToolbarIfVisible();
}

bool ScreenAnnotatorOverlay::handleTextEditorKeyDown(WPARAM vk) {
    if (!m_isEditingText) return false;
    const bool ctrl = isCtrlPressedNow();
    const bool shift = isShiftPressedNow();

    if (vk == VK_ESCAPE) {
        // 防误退铁律：编辑态按 Esc 仅退出当前文本编辑（已有字则提交保留，空框则取消），绝不误关整张画布
        commitActiveTextEdit(/*commit=*/true);
        return true;
    }
    if (vk == VK_TAB) {
        commitActiveTextEdit(/*commit=*/true);
        togglePassthroughOnUiThread();
        return true;
    }
    if (ctrl) {
        if (vk == 'A') {
            annotator_text::selectAll(m_textBuffer, m_textCaret, m_textSelAnchor);
            m_textCaretBlinkTickMs = GetTickCount64();
            renderCanvas();
            return true;
        }
        if (vk == 'C' || vk == 'X') {
            const std::wstring sel = annotator_text::selectedText(m_textBuffer, m_textCaret, m_textSelAnchor);
            if (!sel.empty()) {
                (void)writeClipboardUnicodeText(m_canvasHwnd, sel);
                if (vk == 'X') {
                    (void)annotator_text::deleteSelectionIfAny(m_textBuffer, m_textCaret, m_textSelAnchor);
                    m_textCaretBlinkTickMs = GetTickCount64();
                    syncTextImeWindowPosition();
                    renderCanvas();
                }
            }
            return true;
        }
        if (vk == 'V') {
            std::wstring clip;
            if (readClipboardUnicodeText(m_canvasHwnd, clip) && !clip.empty()) {
                if (annotator_text::insertText(m_textBuffer, m_textCaret, m_textSelAnchor, clip)) {
                    m_textCaretBlinkTickMs = GetTickCount64();
                    syncTextImeWindowPosition();
                    renderCanvas();
                }
            }
            return true;
        }
        if (vk == VK_OEM_PLUS || vk == VK_ADD) {
            setFontSize(stepAnnotatorFontSize(m_activeFontSize, 2.0f));
            return true;
        }
        if (vk == VK_OEM_MINUS || vk == VK_SUBTRACT) {
            setFontSize(stepAnnotatorFontSize(m_activeFontSize, -2.0f));
            return true;
        }
        if (vk == VK_RETURN) {
            commitActiveTextEdit(/*commit=*/true);
            return true;
        }
        if (vk == 'Z' || vk == 'Y') {
            commitActiveTextEdit(/*commit=*/true);
            if (vk == 'Z' && !shift) performUndo();
            else performRedo();
            return true;
        }
    }

    switch (vk) {
        case VK_LEFT:
            annotator_text::moveCaretHorizontal(m_textBuffer, m_textCaret, m_textSelAnchor, -1, shift, ctrl);
            m_textCaretBlinkTickMs = GetTickCount64();
            syncTextImeWindowPosition();
            renderCanvas();
            return true;
        case VK_RIGHT:
            annotator_text::moveCaretHorizontal(m_textBuffer, m_textCaret, m_textSelAnchor, 1, shift, ctrl);
            m_textCaretBlinkTickMs = GetTickCount64();
            syncTextImeWindowPosition();
            renderCanvas();
            return true;
        case VK_UP:
            annotator_text::moveCaretVertical(m_textBuffer, m_textCaret, m_textSelAnchor, -1, shift);
            m_textCaretBlinkTickMs = GetTickCount64();
            syncTextImeWindowPosition();
            renderCanvas();
            return true;
        case VK_DOWN:
            annotator_text::moveCaretVertical(m_textBuffer, m_textCaret, m_textSelAnchor, 1, shift);
            m_textCaretBlinkTickMs = GetTickCount64();
            syncTextImeWindowPosition();
            renderCanvas();
            return true;
        case VK_HOME:
            annotator_text::moveCaretLineBoundary(m_textBuffer, m_textCaret, m_textSelAnchor, false, shift);
            m_textCaretBlinkTickMs = GetTickCount64();
            syncTextImeWindowPosition();
            renderCanvas();
            return true;
        case VK_END:
            annotator_text::moveCaretLineBoundary(m_textBuffer, m_textCaret, m_textSelAnchor, true, shift);
            m_textCaretBlinkTickMs = GetTickCount64();
            syncTextImeWindowPosition();
            renderCanvas();
            return true;
        case VK_DELETE:
            if (annotator_text::deleteForward(m_textBuffer, m_textCaret, m_textSelAnchor, ctrl)) {
                m_textCaretBlinkTickMs = GetTickCount64();
                syncTextImeWindowPosition();
                renderCanvas();
            }
            return true;
        default:
            return false;
    }
}

bool ScreenAnnotatorOverlay::handleTextEditorChar(wchar_t ch) {
    if (!m_isEditingText) return false;
    if (ch == 0x08 || ch == 0x7F) {
        if (annotator_text::backspace(m_textBuffer, m_textCaret, m_textSelAnchor, ch == 0x7F)) {
            m_textCaretBlinkTickMs = GetTickCount64();
            syncTextImeWindowPosition();
            renderCanvas();
        }
        return true;
    }
    if (ch == 0x0A) {
        // Ctrl+Enter 提交结束编辑
        commitActiveTextEdit(/*commit=*/true);
        return true;
    }
    if (ch == 0x0D) {
        // Enter 插入换行（与 Tools3000 截图文字标注 100% 统一肌肉记忆）
        if (annotator_text::insertText(m_textBuffer, m_textCaret, m_textSelAnchor, L"\n")) {
            m_textCaretBlinkTickMs = GetTickCount64();
            syncTextImeWindowPosition();
            renderCanvas();
        }
        return true;
    }
    if (ch >= 0x20 || ch == 0x09) {
        const wchar_t buf[2] = {ch, L'\0'};
        if (annotator_text::insertText(m_textBuffer, m_textCaret, m_textSelAnchor, std::wstring_view(buf, 1))) {
            m_textCaretBlinkTickMs = GetTickCount64();
            syncTextImeWindowPosition();
            renderCanvas();
        }
        return true;
    }
    return false;
}

}  // namespace tools3000::ui
