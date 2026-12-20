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
        auto key = bindings::label(id, state.toolbarLayoutChinese);
        return key.empty() ? std::wstring(fallback) : key;
    };
    const bool zh = state.toolbarLayoutChinese;
    // 索引严格保留 0..5 语义兼容，6 = 完整拼图工作台 (Space)，7 = 直接贴图
    std::array<std::wstring, 8> labels = {
        (c.horizontal ? L"↔ " : L"↕ ") + badge("join.axis", L""),
        badge("join.undo", L"↶"),
        badge("join.save", core::trWCstrFor(zh, L"保存", L"Save")),
        L"Esc",
        L"✓ " + badge("join.done", L""),
        L"···",
        std::wstring(core::trWCstrFor(zh, L"工作台", L"Studio")) + L" (Space)",
        std::wstring(core::trWCstrFor(zh, L"贴图", L"Pin")),
    };
    // 视觉展示顺序：方向 | 撤销 | 工作台(Space) | 贴图 | 保存 | Esc | 完成 | ···
    constexpr std::array<int, 8> kOrder = {0, 1, 6, 7, 2, 3, 4, 5};
    std::array<int, 9> edges{};
    edges[0] = 122;
    for (int slot = 0; slot < 8; ++slot) {
        const int id = kOrder[slot];
        const int minW = (id == 5) ? 38 : (id == 6 ? 94 : 58);
        const int estW = 16 + static_cast<int>(labels[id].size()) * 8;
        edges[slot + 1] = edges[slot] + (std::max)(minW, estW);
    }
    const float total = static_cast<float>(edges[8] + 6);
    const float unit = (std::min)(s, (vp.right - vp.left) / total);
    const float width = total * unit;
    const float height = 42.0f * unit;
    const float x = (std::max)(vp.left, (std::min)(anchor.left, vp.right - width));
    const float y = (std::max)(vp.top, (std::min)(anchor.top, vp.bottom - height));

    const auto palette = FloatingGlassBar::resolveThemePalette();
    FloatingGlassBar::drawGlassPanel(
        m_renderTarget.Get(),
        D2D1::RectF(x, y, x + width, y + height),
        11.0f * unit,
        palette.isDark,
        unit);

    ComPtr<ID2D1SolidColorBrush> textBrush, accentBrush, onAccentBrush, hoverBrush, pressBrush, mutedBrush, divBrush;
    m_renderTarget->CreateSolidColorBrush(palette.primaryText, textBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(palette.accent, accentBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(palette.onAccent, onAccentBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(palette.hoverBg, hoverBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(palette.pressBg, pressBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(palette.mutedText, mutedBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(palette.divider, divBrush.GetAddressOf());

    const auto size = c.outputSize(frame, c.horizontal);
    const auto status = c.rejected ? std::wstring(L"! 24 / 32 MP")
        : c.regions.size() == 1 ? std::wstring(tools3000::core::trWCstrFor(zh, L"拖选下一块", L"Drag next area"))
        : std::to_wstring(size.width) + L" × " + std::to_wstring(size.height);
    label(status, D2D1::RectF(x + 6.0f * unit, y, x + 118.0f * unit, y + height),
          textBrush ? textBrush.Get() : m_infoTextBrush.Get());
    if (divBrush) {
        m_renderTarget->DrawLine(
            D2D1::Point2F(x + 120.0f * unit, y + 10.0f * unit),
            D2D1::Point2F(x + 120.0f * unit, y + height - 10.0f * unit),
            divBrush.Get(), (std::max)(1.0f, unit));
    }

    for (int slot = 0; slot < 8; ++slot) {
        const int i = kOrder[slot];
        const auto b = D2D1::RectF(
            x + edges[slot] * unit + 2.0f * unit,
            y + 5.0f * unit,
            x + edges[slot + 1] * unit - 2.0f * unit,
            y + height - 5.0f * unit);
        c.buttons[i] = cv::Rect(cv::Point(static_cast<int>(b.left), static_cast<int>(b.top)),
                                cv::Point(static_cast<int>(b.right), static_cast<int>(b.bottom)));
        const bool disabled = (c.regions.size() < 2) && (i == 2 || i == 4 || i == 7);
        if (i == 4 && accentBrush && !disabled) {
            accentBrush->SetOpacity(c.pressed == i ? 0.96f : (c.hover == i ? 0.90f : 0.84f));
            m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(b, 8.0f * unit, 8.0f * unit), accentBrush.Get());
            accentBrush->SetOpacity(1.0f);
        } else if (i == 6 && accentBrush) {
            accentBrush->SetOpacity(c.pressed == i ? 0.24f : (c.hover == i ? 0.18f : 0.11f));
            m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(b, 8.0f * unit, 8.0f * unit), accentBrush.Get());
            accentBrush->SetOpacity(1.0f);
        } else if (!disabled && (c.pressed == i || c.hover == i)) {
            auto* bg = (c.pressed == i && pressBrush) ? pressBrush.Get() : hoverBrush.Get();
            if (bg) {
                m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(b, 8.0f * unit, 8.0f * unit), bg);
            }
        }
        ID2D1Brush* ink = textBrush ? textBrush.Get() : m_infoTextBrush.Get();
        if (disabled && mutedBrush) ink = mutedBrush.Get();
        else if (i == 4 && !disabled && onAccentBrush) ink = onAccentBrush.Get();
        else if (i == 6 && accentBrush) ink = accentBrush.Get();
        label(labels[i], b, ink);
    }
}

} // namespace tools3000::capture
