#include "capture/CaptureRendererInternal.h"
#include "capture/CaptureBindings.h"
#include "capture/CaptureToolbarLayout.h"
#include "capture/FloatingGlassBar.h"
#include "core/i18n/UiI18n.h"

namespace tools3000::capture {
using namespace Microsoft::WRL;
using namespace renderer_detail;

void CaptureRenderer::drawCollage(CaptureState& state) {
    auto& c = state.collage;
    const auto surface = m_renderTarget->GetSize();
    const auto frame = state.frozenScreen.size();
    const float s = state.dpiScale;
    m_renderTarget->FillRectangle(D2D1::RectF(0, 0, surface.width, surface.height), m_dimBrush.Get());
    const auto reveal = [&](cv::Rect r) {
        r &= cv::Rect(cv::Point{}, frame);
        if (r.empty()) return;
        const auto rect = D2D1::RectF(float(r.x), float(r.y), float(r.br().x), float(r.br().y));
        if (m_screenBitmap)
            m_renderTarget->DrawBitmap(m_screenBitmap.Get(), rect, 1.0f,
                D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, rect);
        else if (!m_screenTiles.empty())
            drawTiledRegion(m_screenTiles, m_screenTilesW, m_screenTilesH, rect, rect,
                            D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR);
        m_renderTarget->DrawRectangle(rect, m_borderBrush.Get(), s);
    };
    for (const auto& r : c.regions) reveal(r);
    if (c.dragging) reveal(c.draft());
    if (!m_hudBadgeFormat || !m_infoBgBrush || !m_infoTextBrush) return;
    const auto label = [&](const std::wstring& text, D2D1_RECT_F bounds, ID2D1Brush* ink) {
        m_renderTarget->DrawTextW(text.c_str(), static_cast<UINT32>(text.size()),
            m_hudBadgeFormat.Get(), bounds, ink, D2D1_DRAW_TEXT_OPTIONS_CLIP);
    };
    int index = 0;
    for (const auto& r : c.regions) {
        const auto badge = D2D1::RectF(r.x + 3*s, r.y + 3*s, r.x + 27*s, r.y + 25*s);
        m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(badge, 6*s, 6*s), m_infoBgBrush.Get());
        label(std::to_wstring(++index), badge, m_infoTextBrush.Get());
    }
    if (c.dragging) return;
    const auto anchor = state.primaryToolbarRect;
    const auto vp = resolveCaptureViewportBounds(state, anchor, surface);
    auto badge = [&](const char* id, const wchar_t* fallback) {
        auto key = bindings::label(id,state.toolbarLayoutChinese);
        return key.empty() ? std::wstring(fallback) : key;
    };
    const std::wstring labels[] = {(c.horizontal ? L"↔ " : L"↕ ")+badge("join.axis",L""),
        badge("join.undo",L"↶"),badge("join.save",core::trWCstr(L"保存",L"Save")),L"Esc",
        L"✓ "+badge("join.done",L""),L"···"};
    int edges[7]={122};
    for (int i=0;i<6;++i) edges[i+1]=edges[i]+(std::max)(i==5?38:60,16+int(labels[i].size())*8);
    const float total = static_cast<float>(edges[6]+4);
    const float unit = std::min(s, (vp.right - vp.left) / total), width = total*unit, height = 40*unit;
    const float x = std::max(vp.left, std::min(anchor.left, vp.right - width)), y = std::max(vp.top, std::min(anchor.top, vp.bottom - height));
    m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(D2D1::RectF(x, y, x+width, y+height), 10*unit, 10*unit), m_infoBgBrush.Get());
    const auto size = c.outputSize(frame, c.horizontal);
    const auto status = c.rejected ? std::wstring(L"! 24 / 32 MP")
        : c.regions.size() == 1 ? std::wstring(tools3000::core::trWCstr(L"拖选下一块", L"Drag next area"))
        : std::to_wstring(size.width) + L" × " + std::to_wstring(size.height);
    label(status, D2D1::RectF(x, y, x+122*unit, y+height), m_infoTextBrush.Get());
    const auto palette = FloatingGlassBar::resolveThemePalette();
    ComPtr<ID2D1SolidColorBrush> accent; m_renderTarget->CreateSolidColorBrush(palette.accentText, accent.GetAddressOf());
    for (int i = 0; i < 6; ++i) {
        const auto b = D2D1::RectF(x+edges[i]*unit, y+4*unit, x+edges[i+1]*unit, y+36*unit);
        c.buttons[i] = cv::Rect(cv::Point(int(b.left), int(b.top)), cv::Point(int(b.right), int(b.bottom)));
        if (accent && (c.hover == i || c.pressed == i || i == 4)) {
            accent->SetOpacity(c.pressed == i ? 0.24f : c.hover == i ? 0.17f : 0.10f);
            m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(b, 7*unit, 7*unit), accent.Get()); accent->SetOpacity(1);
        }
        label(labels[i], b, i == 4 && accent ? accent.Get() : m_infoTextBrush.Get());
    }
}

} // namespace tools3000::capture
