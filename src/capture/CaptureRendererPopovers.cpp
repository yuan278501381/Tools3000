// ─────────────────────────────────────────────────────────────────────────────
// CaptureRendererPopovers.cpp — 截图下拉菜单（含美化外壳内嵌滑块）与样式属性微面板渲染
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/CaptureRendererInternal.h"
#include "capture/CaptureBindings.h"
#include "capture/CaptureDropdownMenu.h"
#include "capture/CaptureStylePopover.h"
#include "capture/CaptureHoverMenuPolicy.h"
#include "capture/CaptureHudPalette.h"
#include "capture/CaptureHudRimStyle.h"
#include "capture/CaptureInteractionPolicy.h"
#include "capture/CaptureToolbarLayout.h"
#include "capture/CaptureVectorIcons.h"
#include "capture/FloatingGlassBar.h"
#include "capture/HudAvoidanceEngine.h"
#include "capture/NumberBadgeFormatter.h"
#include "capture/TextAnnotationHelper.h"
#include "core/i18n/UiI18n.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinUtils.h"
#include <d2d1_1.h>
#include <algorithm>
#include <cmath>
#include <format>
#include <utility>

using namespace Microsoft::WRL;

namespace tools3000::capture {

using namespace renderer_detail;

void CaptureRenderer::drawDropdownMenu(CaptureState& state) {
    if (state.dropdownMenu.type == DropdownType::None || state.dropdownMenu.items.empty() || !m_renderTarget) return;

    const float scale = resolveToolbarUiRenderScale(state);
    const auto pal = FloatingGlassBar::resolveThemePalette();
    const bool isDark = pal.isDark;
    const bool isCascadingCheckMenu = (state.dropdownMenu.type == DropdownType::RecordMoreSettings ||
                                       state.dropdownMenu.type == DropdownType::TextStylePanel);

    // 滚动视口治理：超过 12 项（如展开 100+ 系统字体）启用平滑滚轮窗口 + 右侧精致微晶滚动条
    constexpr size_t kMaxVisibleDropdownRows = 12;
    const size_t totalCount = state.dropdownMenu.items.size();
    const bool isScrollable = (totalCount > kMaxVisibleDropdownRows);
    const size_t visibleCount = isScrollable ? kMaxVisibleDropdownRows : totalCount;
    const int maxScrollOffset = isScrollable ? static_cast<int>(totalCount - visibleCount) : 0;
    state.dropdownMenu.scrollOffset = std::clamp(state.dropdownMenu.scrollOffset, 0, maxScrollOffset);
    state.dropdownMenu.visibleItemCount = static_cast<int>(visibleCount);
    const size_t startIdx = static_cast<size_t>(state.dropdownMenu.scrollOffset);
    const size_t endIdx = (std::min)(totalCount, startIdx + visibleCount);

    // 按需缓存字体预览 IDWriteTextFormat（上限 32 项，零内存泄漏，实时所见即所得）
    auto resolvePreviewFormat = [&](const std::wstring& familyName) -> IDWriteTextFormat* {
        if (familyName.empty() || !m_dwriteFactory) return m_infoTextFormat.Get();
        auto it = m_fontPreviewFormatCache.find(familyName);
        if (it != m_fontPreviewFormatCache.end() && it->second) {
            return it->second.Get();
        }
        if (m_fontPreviewFormatCache.size() >= 32) {
            m_fontPreviewFormatCache.clear();
        }
        Microsoft::WRL::ComPtr<IDWriteTextFormat> fmt;
        const float fontSize = 12.6f * scale;
        if (SUCCEEDED(m_dwriteFactory->CreateTextFormat(
                familyName.c_str(), nullptr,
                DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL,
                fontSize, L"", fmt.GetAddressOf())) && fmt) {
            fmt->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
            fmt->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            fmt->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            IDWriteTextFormat* raw = fmt.Get();
            m_fontPreviewFormatCache.emplace(familyName, std::move(fmt));
            return raw;
        }
        return m_infoTextFormat.Get();
    };

    // 1. 响应式微晶双列排版框架：严格测量可见项主标题与辅助描述的最大宽度
    float maxLabelW = 0.0f;
    float maxHintW = 0.0f;
    bool hasAnySwatch = false;
    bool hasAnyChild = false;

    for (size_t i = startIdx; i < endIdx; ++i) {
        const auto& it = state.dropdownMenu.items[i];
        if (it.isSeparator) continue;
        if (!it.label.empty()) {
            IDWriteTextFormat* f = resolvePreviewFormat(it.previewFontFamily);
            D2D1_SIZE_F lsz = measureText(it.label, f);
            const float cappedW = (std::min)(lsz.width, 210.0f * scale);
            if (cappedW > maxLabelW) maxLabelW = cappedW;
        }
        if (!it.hint.empty()) {
            D2D1_SIZE_F hsz = measureText(it.hint, m_infoTextFormat.Get());
            if (hsz.width > maxHintW) maxHintW = hsz.width;
        }
        if (it.hasSwatch) hasAnySwatch = true;
        if (it.hasChildMenu) hasAnyChild = true;
    }

    // 几何规格与自适应留白 (MECE 双列对齐，杜绝重叠与横向跑动)
    const float itemH = 32.0f * scale;
    const float sepH = 10.0f * scale;
    const float padY = 7.0f * scale;
    const float padX = 10.0f * scale;
    const float swatchSpace = hasAnySwatch ? (12.0f * scale + 10.0f * scale) : 0.0f;
    const float leadCheckSpace = isCascadingCheckMenu ? (22.0f * scale) : 0.0f;
    const float columnGap = (maxHintW > 0.0f) ? 20.0f * scale : 0.0f; // 保证主副文本之间有绝对安全的呼吸间距
    const float scrollBarSpace = isScrollable ? (10.0f * scale) : 0.0f;
    const float checkSpace = (isCascadingCheckMenu
        ? (hasAnyChild ? 22.0f * scale : 8.0f * scale)
        : 24.0f * scale) + scrollBarSpace;

    float contentW = swatchSpace + leadCheckSpace + maxLabelW + columnGap + maxHintW + checkSpace;
    float menuW = contentW + padX * 2.0f + 16.0f * scale;
    const bool showEmbeddedSlider =
        state.dropdownMenu.hasEmbeddedSlider &&
        state.dropdownMenu.type == DropdownType::BeautyShellPadding;
    const float minMenuW = (showEmbeddedSlider
        ? 192.0f
        : (isCascadingCheckMenu ? 156.0f : (maxHintW > 0.0f ? 144.0f : 112.0f))) * scale;
    if (menuW < minMenuW) menuW = minMenuW;

    float totalItemsH = 0.0f;
    for (size_t i = startIdx; i < endIdx; ++i) {
        totalItemsH += state.dropdownMenu.items[i].isSeparator ? sepH : itemH;
    }
    const float embeddedSliderH = showEmbeddedSlider ? (62.0f * scale) : 0.0f;
    float menuH = padY * 2.0f + totalItemsH + embeddedSliderH;

    const auto& anchor = state.dropdownMenu.anchorButtonRect;
    auto rtSize = m_renderTarget->GetSize();
    const D2D1_RECT_F vp = resolveCaptureViewportBounds(state, anchor, rtSize);
    const float edgePad = 4.0f * scale;
    const float minMenuX = vp.left + edgePad;
    const float minMenuY = vp.top + edgePad;
    const float maxMenuX = (std::max)(minMenuX, vp.right - menuW - edgePad);
    const float maxMenuY = (std::max)(minMenuY, vp.bottom - menuH - edgePad);

    float menuX = std::clamp(anchor.left, minMenuX, maxMenuX);

    // 双向跨工具栏避让：若触发按钮正上方紧贴另一条工具栏（如二级栏在主工具栏下方），优先向下弹出；
    // 若优先向上但顶部空间不足向下翻转时，自动跨过紧贴的下层二级属性栏，绝不遮挡相邻工具栏！
    const float gapY = 6.0f * scale;
    float combinedTop = anchor.top;
    float combinedBottom = anchor.bottom;
    bool barAboveAnchor = false;
    bool barBelowAnchor = false;
    auto inspectBarForDropdown = [&](const D2D1_RECT_F& bar) {
        if (bar.right <= bar.left || bar.bottom <= bar.top) return;
        combinedTop = (std::min)(combinedTop, bar.top);
        combinedBottom = (std::max)(combinedBottom, bar.bottom);
        const bool xOverlap = (menuX < bar.right + 4.0f * scale) && (menuX + menuW > bar.left - 4.0f * scale);
        if (!xOverlap) return;
        if (bar.bottom <= anchor.top + 4.0f * scale && anchor.top - bar.bottom <= 22.0f * scale) {
            barAboveAnchor = true;
        }
        if (bar.top >= anchor.bottom - 4.0f * scale && bar.top - anchor.bottom <= 22.0f * scale) {
            barBelowAnchor = true;
        }
    };
    inspectBarForDropdown(state.primaryToolbarRect);
    inspectBarForDropdown(state.secondaryToolbarRect);

    float menuY = 0.0f;
    if (barAboveAnchor && !barBelowAnchor) {
        // 触发按钮所在栏位于另一条栏下方 -> 优先向下弹出，绝不反扑压住上方主工具栏
        menuY = anchor.bottom + gapY;
        if (menuY + menuH > vp.bottom - edgePad) {
            menuY = combinedTop - menuH - gapY;
        }
    } else if (barBelowAnchor && !barAboveAnchor) {
        // 触发按钮所在栏位于另一条栏上方（向上生长二级栏）-> 优先向上弹出，绝不压住下方主工具栏
        menuY = anchor.top - menuH - gapY;
        if (menuY < minMenuY) {
            menuY = combinedBottom + gapY;
        }
    } else {
        menuY = (barAboveAnchor ? combinedTop : anchor.top) - menuH - gapY;
        if (menuY < minMenuY) {
            menuY = (barBelowAnchor ? combinedBottom : anchor.bottom) + gapY;
        }
    }
    menuY = std::clamp(menuY, minMenuY, maxMenuY);

    state.dropdownMenu.menuRect = D2D1::RectF(menuX, menuY, menuX + menuW, menuY + menuH);

    // 2. 绘制微晶玻璃浮岛底板（11px 柔润圆角，与主工具栏和样式面板统一）
    FloatingGlassBar::drawGlassPanel(m_renderTarget.Get(), state.dropdownMenu.menuRect, 11.0f * scale, isDark, scale);

    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> textBrush, hintBrush, checkBrush;
    m_renderTarget->CreateSolidColorBrush(
        pal.primaryText,
        textBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        pal.secondaryText,
        hintBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        pal.accentText,
        checkBrush.GetAddressOf());

    // 确保文本格式作用域隔离为左对齐、垂直居中、不自动换行
    TextFormatScope menuTextScope(m_infoTextFormat.Get(), DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);

    // 3. 绘制可见选项 (双列严格对齐 + 所见即所得字体预览 + 级联子菜单)
    for (auto& it : state.dropdownMenu.items) {
        it.rect = {};
        it.isHovered = false;
    }

    float curY = menuY + padY;
    const float labelStartX = menuX + padX + 8.0f * scale + swatchSpace + leadCheckSpace;
    const float hintStartX = labelStartX + maxLabelW + columnGap;
    const float itemRightEdge = menuX + menuW - padX - scrollBarSpace;

    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> sepBrush;
    m_renderTarget->CreateSolidColorBrush(
        isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.11f) : D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.09f),
        sepBrush.GetAddressOf());

    for (size_t i = startIdx; i < endIdx; ++i) {
        auto& item = state.dropdownMenu.items[i];
        if (item.isSeparator) {
            item.rect = D2D1::RectF(menuX + padX, curY, itemRightEdge, curY + sepH);
            item.isHovered = false;
            if (sepBrush) {
                const float lineY = std::floor(curY + sepH * 0.5f) + 0.5f;
                m_renderTarget->DrawLine(
                    D2D1::Point2F(menuX + padX + 4.0f * scale, lineY),
                    D2D1::Point2F(itemRightEdge - 4.0f * scale, lineY),
                    sepBrush.Get(), 1.0f * scale);
            }
            curY += sepH;
            continue;
        }

        item.rect = D2D1::RectF(menuX + padX, curY, itemRightEdge, curY + itemH);

        const bool isActiveParent = (static_cast<int>(i) == state.dropdownMenu.activeParentIndex && item.hasChildMenu);
        bool isHover = (static_cast<int>(i) == state.dropdownMenu.hoveredIndex) || isActiveParent;
        item.isHovered = isHover;

        const bool highlightPill = isHover || (!isCascadingCheckMenu && item.isSelected);
        if (highlightPill) {
            FloatingGlassBar::drawButtonPill(
                m_renderTarget.Get(), item.rect, 6.0f * scale,
                isHover, (!isCascadingCheckMenu && item.isSelected), false, false, 1.0f, isDark);
        }

        // 微型渐变色板圆球
        if (item.hasSwatch) {
            float swatchRadius = 6.0f * scale;
            float swatchCx = item.rect.left + 8.0f * scale + swatchRadius;
            float swatchCy = curY + itemH * 0.5f;

            D2D1_GRADIENT_STOP swatchStops[2];
            swatchStops[0].position = 0.0f; swatchStops[0].color = item.swatchColor1;
            swatchStops[1].position = 1.0f; swatchStops[1].color = item.swatchColor2;

            Microsoft::WRL::ComPtr<ID2D1GradientStopCollection> scCol;
            if (SUCCEEDED(m_renderTarget->CreateGradientStopCollection(swatchStops, 2, scCol.GetAddressOf())) && scCol) {
                Microsoft::WRL::ComPtr<ID2D1LinearGradientBrush> scBrush;
                auto scProps = D2D1::LinearGradientBrushProperties(
                    D2D1::Point2F(swatchCx - swatchRadius, swatchCy - swatchRadius),
                    D2D1::Point2F(swatchCx + swatchRadius, swatchCy + swatchRadius));
                if (SUCCEEDED(m_renderTarget->CreateLinearGradientBrush(scProps, scCol.Get(), scBrush.GetAddressOf())) && scBrush) {
                    auto ellipse = D2D1::Ellipse(D2D1::Point2F(swatchCx, swatchCy), swatchRadius, swatchRadius);
                    m_renderTarget->FillEllipse(ellipse, scBrush.Get());
                    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> scBorder;
                    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.15f), scBorder.GetAddressOf());
                    if (scBorder) m_renderTarget->DrawEllipse(ellipse, scBorder.Get(), 1.0f);
                }
            }
        }

        // 级联设置主菜单：左侧选中对勾 (与 FocuSee 原生视觉 1:1 对齐)
        if (isCascadingCheckMenu && item.isSelected && textBrush) {
            const float ckX = item.rect.left + 13.0f * scale;
            const float ckY = curY + itemH * 0.5f;
            D2D1_POINT_2F p1{ckX - 4.2f * scale, ckY + 0.2f * scale};
            D2D1_POINT_2F p2{ckX - 1.2f * scale, ckY + 3.2f * scale};
            D2D1_POINT_2F p3{ckX + 4.8f * scale, ckY - 3.0f * scale};
            m_renderTarget->DrawLine(p1, p2, textBrush.Get(), 1.85f * scale);
            m_renderTarget->DrawLine(p2, p3, textBrush.Get(), 1.85f * scale);
        }

        // 绘制标题 Label (首列，若带 previewFontFamily 则用真实字体实时渲染预览)
        IDWriteTextFormat* labelFmt = resolvePreviewFormat(item.previewFontFamily);
        if (labelFmt && textBrush && !item.label.empty()) {
            D2D1_RECT_F textRect = D2D1::RectF(labelStartX, curY, labelStartX + maxLabelW + 4.0f * scale, curY + itemH);
            m_renderTarget->DrawText(item.label.c_str(), static_cast<UINT32>(item.label.size()),
                                     labelFmt, textRect, textBrush.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }

        // 绘制副标题 Hint (次列：全列表横向绝对统一对齐，杜绝跑动与重叠)
        if (m_infoTextFormat && hintBrush && !item.hint.empty()) {
            D2D1_RECT_F hintRect = D2D1::RectF(hintStartX, curY, item.rect.right - (checkSpace - scrollBarSpace), curY + itemH);
            m_renderTarget->DrawText(item.hint.c_str(), static_cast<UINT32>(item.hint.size()),
                                     m_infoTextFormat.Get(), hintRect, hintBrush.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }

        // 右侧子菜单箭头 `>` 或常规选中对勾
        if (item.hasChildMenu && hintBrush) {
            const float chevBox = 14.0f * scale;
            const float chevCx = item.rect.right - 12.0f * scale;
            const float chevCy = curY + itemH * 0.5f;
            D2D1_RECT_F chevRect = D2D1::RectF(
                chevCx - chevBox * 0.5f, chevCy - chevBox * 0.5f,
                chevCx + chevBox * 0.5f, chevCy + chevBox * 0.5f);
            CaptureVectorIcons::renderIcon(
                m_renderTarget.Get(), m_d2dFactory.Get(),
                CaptureIconId::UiChevronRight, chevRect,
                isHover ? textBrush.Get() : hintBrush.Get(), scale);
        } else if (!isCascadingCheckMenu && item.isSelected && checkBrush) {
            float ckX = item.rect.right - 14.0f * scale;
            float ckY = curY + itemH * 0.5f;
            D2D1_POINT_2F p1{ckX - 4.0f * scale, ckY};
            D2D1_POINT_2F p2{ckX - 1.0f * scale, ckY + 3.0f * scale};
            D2D1_POINT_2F p3{ckX + 5.0f * scale, ckY - 3.0f * scale};
            m_renderTarget->DrawLine(p1, p2, checkBrush.Get(), 1.8f * scale);
            m_renderTarget->DrawLine(p2, p3, checkBrush.Get(), 1.8f * scale);
        }

        curY += itemH;
    }

    // 3.4 内嵌 0~96px 连续微调滑块区（留白菜单专用：支持自由拖动任意像素 + 实时数值显示）
    state.dropdownMenu.sliderSectionRect = {};
    state.dropdownMenu.sliderTrackRect = {};
    if (showEmbeddedSlider) {
        const float secTop = curY;
        const float secBottom = menuY + menuH - padY;
        state.dropdownMenu.sliderSectionRect = D2D1::RectF(menuX + padX, secTop, itemRightEdge, secBottom);

        if (sepBrush) {
            const float divY = std::floor(secTop + 4.0f * scale) + 0.5f;
            m_renderTarget->DrawLine(
                D2D1::Point2F(menuX + padX + 4.0f * scale, divY),
                D2D1::Point2F(itemRightEdge - 4.0f * scale, divY),
                sepBrush.Get(), 1.0f * scale);
        }

        const bool zh = state.toolbarLayoutChinese;
        const std::wstring sliderTitle = tools3000::core::trWCstrFor(zh, L"手动微调", L"Custom");
        const bool isAutoPad = (state.beautyShell.padding == kBeautyPaddingAuto);
        const int curSliderVal = isAutoPad
            ? std::clamp(state.dropdownMenu.sliderValue, state.dropdownMenu.sliderMin, state.dropdownMenu.sliderMax)
            : std::clamp(state.beautyShell.padding, state.dropdownMenu.sliderMin, state.dropdownMenu.sliderMax);
        state.dropdownMenu.sliderValue = curSliderVal;
        const std::wstring valBadgeStr = isAutoPad
            ? tools3000::core::trWCstrFor(zh, L"自动", L"Auto")
            : std::format(L"{} px", state.beautyShell.padding);

        ComPtr<ID2D1SolidColorBrush> badgeBg, badgeText, trackBg, trackFill, thumbBg, thumbBorder, thumbGlow;
        m_renderTarget->CreateSolidColorBrush(pal.accentSoftBg, badgeBg.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(pal.accentText, badgeText.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(
            isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.14f)
                   : D2D1::ColorF(203.0f / 255.0f, 213.0f / 255.0f, 225.0f / 255.0f, 0.96f),
            trackBg.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(pal.accent, trackFill.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f), thumbBg.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(pal.accent, thumbBorder.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(pal.accentSoftBg, thumbGlow.GetAddressOf());

        const float headerTop = secTop + 9.0f * scale;
        const float headerH = 18.0f * scale;
        const float innerLeft = menuX + padX + 8.0f * scale;
        const float innerRight = itemRightEdge - 8.0f * scale;
        const float valW = (std::max)(42.0f * scale, measureText(valBadgeStr, m_infoTextFormat.Get()).width + 12.0f * scale);
        const D2D1_RECT_F badgeRc = D2D1::RectF(innerRight - valW, headerTop, innerRight, headerTop + headerH);

        if (m_infoTextFormat && textBrush) {
            const D2D1_RECT_F titleRc = D2D1::RectF(innerLeft, headerTop, (std::max)(innerLeft, badgeRc.left - 6.0f * scale), headerTop + headerH);
            m_renderTarget->DrawText(sliderTitle.c_str(), static_cast<UINT32>(sliderTitle.size()),
                                     m_infoTextFormat.Get(), titleRc, textBrush.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
        if (badgeBg) {
            m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(badgeRc, 4.0f * scale, 4.0f * scale), badgeBg.Get());
        }
        if (m_infoTextFormat && badgeText) {
            TextFormatScope badgeScope(m_infoTextFormat.Get(), DWRITE_TEXT_ALIGNMENT_CENTER,
                                       DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
            m_renderTarget->DrawText(valBadgeStr.c_str(), static_cast<UINT32>(valBadgeStr.size()),
                                     m_infoTextFormat.Get(), badgeRc, badgeText.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }

        const float trackY = headerTop + headerH + 11.0f * scale;
        const float trackH = 5.0f * scale;
        const D2D1_RECT_F tr = D2D1::RectF(innerLeft, trackY, innerRight, trackY + trackH);
        state.dropdownMenu.sliderTrackRect = tr;

        if (trackBg) {
            m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(tr, 2.5f * scale, 2.5f * scale), trackBg.Get());
        }
        const int span = (std::max)(1, state.dropdownMenu.sliderMax - state.dropdownMenu.sliderMin);
        const float pct = std::clamp(
            static_cast<float>(curSliderVal - state.dropdownMenu.sliderMin) / static_cast<float>(span),
            0.0f, 1.0f);
        const float thumbX = tr.left + pct * (tr.right - tr.left);
        const float thumbY = trackY + trackH * 0.5f;
        if (trackFill && thumbX > tr.left) {
            m_renderTarget->FillRoundedRectangle(
                D2D1::RoundedRect(D2D1::RectF(tr.left, trackY, thumbX, trackY + trackH), 2.5f * scale, 2.5f * scale),
                trackFill.Get());
        }
        const float thumbR = (state.dropdownMenu.isDraggingSlider ? 6.8f : 5.6f) * scale;
        if (thumbGlow) {
            m_renderTarget->FillEllipse(D2D1::Ellipse(D2D1::Point2F(thumbX, thumbY), thumbR + 2.6f * scale, thumbR + 2.6f * scale), thumbGlow.Get());
        }
        if (thumbBg) {
            m_renderTarget->FillEllipse(D2D1::Ellipse(D2D1::Point2F(thumbX, thumbY), thumbR, thumbR), thumbBg.Get());
        }
        if (thumbBorder) {
            m_renderTarget->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(thumbX, thumbY), thumbR, thumbR), thumbBorder.Get(), 1.5f * scale);
        }

        if (m_infoTextFormat && hintBrush) {
            const float rangeTop = trackY + trackH + 4.0f * scale;
            const float rangeBot = (std::max)(rangeTop + 12.0f * scale, secBottom);
            const std::wstring minLbl = std::format(L"{}", state.dropdownMenu.sliderMin);
            const std::wstring maxLbl = std::format(L"{} px", state.dropdownMenu.sliderMax);
            m_renderTarget->DrawText(minLbl.c_str(), static_cast<UINT32>(minLbl.size()),
                                     m_infoTextFormat.Get(), D2D1::RectF(innerLeft, rangeTop, innerLeft + 36.0f * scale, rangeBot),
                                     hintBrush.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
            TextFormatScope rightScope(m_infoTextFormat.Get(), DWRITE_TEXT_ALIGNMENT_TRAILING,
                                       DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
            m_renderTarget->DrawText(maxLbl.c_str(), static_cast<UINT32>(maxLbl.size()),
                                     m_infoTextFormat.Get(), D2D1::RectF(innerRight - 56.0f * scale, rangeTop, innerRight, rangeBot),
                                     hintBrush.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    }

    // 3.5 长列表可视化微晶滚动滑块（直观提示可滚轮上下浏览全部系统字体）
    if (isScrollable && maxScrollOffset > 0) {
        const float trackX = menuX + menuW - 7.5f * scale;
        const float trackTop = menuY + padY + 4.0f * scale;
        const float trackBottom = menuY + menuH - padY - 4.0f * scale;
        const float trackH = (std::max)(24.0f * scale, trackBottom - trackTop);
        const float ratio = static_cast<float>(visibleCount) / static_cast<float>(totalCount);
        const float thumbH = (std::max)(24.0f * scale, trackH * ratio);
        const float progress = static_cast<float>(state.dropdownMenu.scrollOffset) / static_cast<float>(maxScrollOffset);
        const float thumbY = trackTop + (trackH - thumbH) * progress;

        Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> trackBrush, thumbBrush;
        m_renderTarget->CreateSolidColorBrush(
            isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.08f) : D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.07f),
            trackBrush.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(
            isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.34f) : D2D1::ColorF(0.15f, 0.22f, 0.32f, 0.32f),
            thumbBrush.GetAddressOf());
        if (trackBrush) {
            auto tRect = D2D1::RoundedRect(D2D1::RectF(trackX, trackTop, trackX + 3.5f * scale, trackBottom), 1.75f * scale, 1.75f * scale);
            m_renderTarget->FillRoundedRectangle(tRect, trackBrush.Get());
        }
        if (thumbBrush) {
            auto thRect = D2D1::RoundedRect(D2D1::RectF(trackX, thumbY, trackX + 3.5f * scale, thumbY + thumbH), 1.75f * scale, 1.75f * scale);
            m_renderTarget->FillRoundedRectangle(thRect, thumbBrush.Get());
        }
    }

    // 4. 若当前激活了二级级联子菜单（优先向左弹出，空间不足自动向右翻转）
    state.dropdownMenu.childMenuRect = {};
    if (state.dropdownMenu.activeParentIndex >= 0 &&
        state.dropdownMenu.activeParentIndex < static_cast<int>(state.dropdownMenu.items.size())) {
        auto& parent = state.dropdownMenu.items[state.dropdownMenu.activeParentIndex];
        if (parent.hasChildMenu && !parent.childItems.empty()) {
            float maxChildW = 0.0f;
            for (const auto& ci : parent.childItems) {
                if (!ci.label.empty()) {
                    D2D1_SIZE_F csz = measureText(ci.label, m_infoTextFormat.Get());
                    if (csz.width > maxChildW) maxChildW = csz.width;
                }
            }
            float childW = (std::max)(118.0f * scale, maxChildW + 26.0f * scale + padX * 2.0f + 14.0f * scale);
            float childH = padY * 2.0f + static_cast<float>(parent.childItems.size()) * itemH;
            const float sideGap = 6.0f * scale;
            float childX = menuX - childW - sideGap;
            if (childX < minMenuX) {
                childX = menuX + menuW + sideGap;
                if (childX + childW > vp.right - edgePad) {
                    childX = (std::max)(minMenuX, vp.right - childW - edgePad);
                }
            }
            float childY = std::clamp(
                parent.rect.top - padY,
                minMenuY,
                (std::max)(minMenuY, vp.bottom - childH - edgePad));
            state.dropdownMenu.childMenuRect = D2D1::RectF(childX, childY, childX + childW, childY + childH);

            FloatingGlassBar::drawGlassPanel(m_renderTarget.Get(), state.dropdownMenu.childMenuRect, 11.0f * scale, isDark, scale);

            float cyChild = childY + padY;
            for (size_t c = 0; c < parent.childItems.size(); ++c) {
                auto& cItem = parent.childItems[c];
                cItem.rect = D2D1::RectF(childX + padX, cyChild, childX + childW - padX, cyChild + itemH);
                const bool cHover = (static_cast<int>(c) == state.dropdownMenu.hoveredChildIndex);
                cItem.isHovered = cHover;
                if (cHover || cItem.isSelected) {
                    FloatingGlassBar::drawButtonPill(
                        m_renderTarget.Get(), cItem.rect, 6.0f * scale,
                        cHover, cItem.isSelected, false, false, 1.0f, isDark);
                }
                if (m_infoTextFormat && textBrush && !cItem.label.empty()) {
                    D2D1_RECT_F cTextRect = D2D1::RectF(
                        cItem.rect.left + 10.0f * scale, cyChild,
                        cItem.rect.right - 24.0f * scale, cyChild + itemH);
                    m_renderTarget->DrawText(
                        cItem.label.c_str(), static_cast<UINT32>(cItem.label.size()),
                        m_infoTextFormat.Get(), cTextRect,
                        (cHover || cItem.isSelected) ? textBrush.Get() : hintBrush.Get());
                }
                if (cItem.isSelected && (textBrush || checkBrush)) {
                    ID2D1Brush* ckB = textBrush ? static_cast<ID2D1Brush*>(textBrush.Get()) : static_cast<ID2D1Brush*>(checkBrush.Get());
                    const float ckX = cItem.rect.right - 13.0f * scale;
                    const float ckY = cyChild + itemH * 0.5f;
                    D2D1_POINT_2F p1{ckX - 4.2f * scale, ckY + 0.2f * scale};
                    D2D1_POINT_2F p2{ckX - 1.2f * scale, ckY + 3.2f * scale};
                    D2D1_POINT_2F p3{ckX + 4.8f * scale, ckY - 3.0f * scale};
                    m_renderTarget->DrawLine(p1, p2, ckB, 1.85f * scale);
                    m_renderTarget->DrawLine(p2, p3, ckB, 1.85f * scale);
                }
                cyChild += itemH;
            }
        }
    }
}

void CaptureRenderer::drawStylePopover(CaptureState& state) {
    if (state.stylePopover.type == StylePopoverType::None || !m_renderTarget) return;

    const float scale = resolveToolbarUiRenderScale(state);
    layoutStylePopover(state, m_renderTarget->GetSize(), scale);
    const auto& pop = state.stylePopover;
    if (pop.popupRect.right <= pop.popupRect.left || pop.popupRect.bottom <= pop.popupRect.top) return;

    const auto pal = FloatingGlassBar::resolveThemePalette();
    const bool isDark = pal.isDark;
    const bool zh = state.toolbarLayoutChinese;
    const bool featureOn = isStylePopoverFeatureEnabled(state, pop.type);
    const bool curved = (state.activeElement && state.activeElement->tool == MarkupTool::Text)
        ? state.activeElement->isCurvedText
        : state.currentCurvedTextMode;

    // 1. 真正透光的微晶毛玻璃浮岛面板底板（移除原先覆盖毛玻璃的 100% 实心底涂）
    FloatingGlassBar::drawGlassPanel(m_renderTarget.Get(), pop.popupRect, 13.f * scale, isDark, scale);
    auto paper = pal.panelBg;
    paper.a = 1.f;

    ComPtr<ID2D1SolidColorBrush> titleBrush, mutedBrush, sepBrush, pillBgBrush, pillRimBrush;
    ComPtr<ID2D1SolidColorBrush> activeBgBrush, activeRimBrush, activeTextBrush, hoverBgBrush;
    m_renderTarget->CreateSolidColorBrush(pal.primaryText, titleBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.secondaryText, mutedBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.divider, sepBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.065f)
               : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.045f),
        pillBgBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.12f)
               : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.09f),
        pillRimBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.accentSoftBg, activeBgBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.accentBorder, activeRimBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.accentText, activeTextBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.hoverBg, hoverBgBrush.GetAddressOf());

    auto titleRect = pop.titleRect;
    if (pop.type == StylePopoverType::TextColor && m_hudBadgeFormat && mutedBrush) {
        // Report the document color, never the display-transformed brush.
        auto rgb = resolveStylePopoverActiveColor(state, pop.type);
        if (pop.hoveredHitIndex >= 0 && static_cast<size_t>(pop.hoveredHitIndex) < pop.hitItems.size()) {
            const auto& hovered = pop.hitItems[pop.hoveredHitIndex];
            if (hovered.kind == StylePopoverHitKind::ColorSwatch) rgb = hovered.color;
        }
        const auto hex = std::format(L"#{:02X}{:02X}{:02X}", rgb.r, rgb.g, rgb.b);
        const auto bounds = D2D1::RectF(titleRect.right - 66.f * scale, titleRect.top,
                                        titleRect.right, titleRect.bottom);
        titleRect.right = bounds.left;
        TextFormatScope scope(m_hudBadgeFormat.Get(), DWRITE_TEXT_ALIGNMENT_TRAILING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
        m_renderTarget->DrawTextW(hex.c_str(), static_cast<UINT32>(hex.size()),
                                  m_hudBadgeFormat.Get(), bounds, mutedBrush.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
    }
    const std::wstring title = stylePopoverTitle(state, pop.type, zh);
    if (m_hudPrimaryFormat && titleBrush && !title.empty()) {
        TextFormatScope titleScope(m_hudPrimaryFormat.Get(),
                                   DWRITE_TEXT_ALIGNMENT_LEADING,
                                   DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                                   DWRITE_WORD_WRAPPING_NO_WRAP);
        m_renderTarget->DrawText(title.c_str(), static_cast<UINT32>(title.size()),
                                 m_hudPrimaryFormat.Get(), titleRect, titleBrush.Get(),
                                 D2D1_DRAW_TEXT_OPTIONS_CLIP);
    }

    if (pop.switchTrackRect.right > pop.switchTrackRect.left) {
        const float swH = pop.switchTrackRect.bottom - pop.switchTrackRect.top;
        const float swR = swH * 0.5f;
        const auto swRR = D2D1::RoundedRect(pop.switchTrackRect, swR, swR);
        ComPtr<ID2D1SolidColorBrush> trackBr, knobBr, knobShadowBr;
        const D2D1_COLOR_F trackCol = featureOn
            ? D2D1::ColorF(pal.accent.r * 0.92f + 0.08f * 0.25f,
                           pal.accent.g * 0.94f + 0.06f * 0.42f,
                           pal.accent.b * 0.96f + 0.04f * 0.85f,
                           0.94f)
            : (isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.16f)
                      : D2D1::ColorF(100.0f / 255.0f, 116.0f / 255.0f, 139.0f / 255.0f, 0.24f));
        m_renderTarget->CreateSolidColorBrush(trackCol, trackBr.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.99f), knobBr.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.18f), knobShadowBr.GetAddressOf());
        if (trackBr) m_renderTarget->FillRoundedRectangle(swRR, trackBr.Get());

        const float knobPad = 1.8f * scale;
        const float knobR = (std::max)(2.8f * scale, swR - knobPad);
        const float knobCx = featureOn
            ? (pop.switchTrackRect.right - knobPad - knobR)
            : (pop.switchTrackRect.left + knobPad + knobR);
        const float knobCy = (pop.switchTrackRect.top + pop.switchTrackRect.bottom) * 0.5f;
        if (knobShadowBr) {
            m_renderTarget->FillEllipse(D2D1::Ellipse(D2D1::Point2F(knobCx, knobCy + 0.65f * scale), knobR, knobR), knobShadowBr.Get());
        }
        if (knobBr) {
            m_renderTarget->FillEllipse(D2D1::Ellipse(D2D1::Point2F(knobCx, knobCy), knobR, knobR), knobBr.Get());
        }
    }

    // 3. 分隔线与子区标题（右侧配套等宽清晰数值微标，如 4 px）
    if (pop.colorDividerY > 0.0f && sepBrush) {
        const float lineY = std::floor(pop.colorDividerY) + 0.5f;
        m_renderTarget->DrawLine(
            D2D1::Point2F(pop.popupRect.left + 12.0f * scale, lineY),
            D2D1::Point2F(pop.popupRect.right - 12.0f * scale, lineY),
            sepBrush.Get(), 1.0f * scale);
    }

    auto drawSectionCaption = [&](float yPos, const std::wstring& caption, const std::wstring& rightValue = L"") {
        if (yPos <= 0.0f || caption.empty() || !m_infoTextFormat || !mutedBrush) return;
        const D2D1_RECT_F capRc = D2D1::RectF(
            pop.popupRect.left + 12.0f * scale, yPos,
            pop.popupRect.right - 12.0f * scale, yPos + 16.0f * scale);
        {
            TextFormatScope capScope(m_infoTextFormat.Get(),
                                     DWRITE_TEXT_ALIGNMENT_LEADING,
                                     DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                                     DWRITE_WORD_WRAPPING_NO_WRAP);
            m_renderTarget->DrawText(caption.c_str(), static_cast<UINT32>(caption.size()),
                                     m_infoTextFormat.Get(), capRc, mutedBrush.Get(),
                                     D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
        if (!rightValue.empty() && m_hudBadgeFormat) {
            TextFormatScope valScope(m_hudBadgeFormat.Get(),
                                     DWRITE_TEXT_ALIGNMENT_TRAILING,
                                     DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                                     DWRITE_WORD_WRAPPING_NO_WRAP);
            ID2D1Brush* valBr = featureOn
                ? static_cast<ID2D1Brush*>(titleBrush ? titleBrush.Get() : mutedBrush.Get())
                : static_cast<ID2D1Brush*>(mutedBrush.Get());
            m_renderTarget->DrawTextW(rightValue.c_str(), static_cast<UINT32>(rightValue.size()),
                                      m_hudBadgeFormat.Get(), capRc, valBr,
                                      D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    };

    auto findSelectedWidthValue = [&]() -> int {
        for (const auto& item : pop.hitItems) {
            if (item.kind == StylePopoverHitKind::WidthOption && item.isSelected) {
                return item.intParam;
            }
        }
        if (pop.type == StylePopoverType::ShapeBorder) {
            const bool activeShape = state.activeElement &&
                (state.activeElement->tool == MarkupTool::Rectangle || state.activeElement->tool == MarkupTool::Ellipse);
            return state.effectiveShapeBorderWidth(activeShape ? state.activeElement->tool : state.currentTool);
        }
        if (pop.type == StylePopoverType::TextOutline) {
            return (state.activeElement && state.activeElement->tool == MarkupTool::Text && state.activeElement->hasCustomOutline)
                ? static_cast<int>(std::lround(state.activeElement->outlineThickness))
                : state.currentOutlineWidth;
        }
        if (pop.type == StylePopoverType::TextBoxBorder) {
            return static_cast<int>(std::lround(
                (state.activeElement && state.activeElement->tool == MarkupTool::Text)
                    ? state.activeElement->textBoxBorderWidth
                    : state.currentTextBoxBorderWidth));
        }
        return state.currentStrokeWidth;
    };

    auto findSelectedRadiusValue = [&]() -> int {
        for (const auto& item : pop.hitItems) {
            if (item.kind == StylePopoverHitKind::RadiusOption && item.isSelected) {
                return item.intParam;
            }
        }
        return static_cast<int>(std::lround(
            (state.activeElement && state.activeElement->tool == MarkupTool::Text)
                ? state.activeElement->textBoxCornerRadius
                : state.currentTextBoxCornerRadius));
    };

    if (pop.type == StylePopoverType::ShapeBorder) {
        drawSectionCaption(pop.section1LabelY, tools3000::core::trWCstrFor(zh, L"线型", L"Line Style"));
        drawSectionCaption(pop.section2LabelY, tools3000::core::trWCstrFor(zh, L"粗细", L"Width"),
                           std::format(L"{} px", (std::max)(0, findSelectedWidthValue())));
    } else if (pop.type == StylePopoverType::ShapeFill ||
               pop.type == StylePopoverType::TextColor ||
               pop.type == StylePopoverType::TextBoxFill) {
        drawSectionCaption(pop.section1LabelY, tools3000::core::trWCstrFor(zh, L"不透明度", L"Opacity"));
    } else if (pop.type == StylePopoverType::TextOutline) {
        drawSectionCaption(pop.section1LabelY, tools3000::core::trWCstrFor(zh, L"描边粗细", L"Outline Width"),
                           std::format(L"{} px", (std::max)(0, findSelectedWidthValue())));
    } else if (pop.type == StylePopoverType::TextBoxBorder) {
        drawSectionCaption(pop.section1LabelY, tools3000::core::trWCstrFor(zh, L"线型", L"Line Style"));
        if (!curved) {
            drawSectionCaption(pop.section2LabelY, tools3000::core::trWCstrFor(zh, L"粗细", L"Width"),
                               std::format(L"{} px", (std::max)(0, findSelectedWidthValue())));
            drawSectionCaption(pop.section3LabelY, tools3000::core::trWCstrFor(zh, L"圆角", L"Corner Radius"),
                               std::format(L"{} px", (std::max)(0, findSelectedRadiusValue())));
        }
    } else if (pop.type == StylePopoverType::EffectBrushStyle) {
        const std::wstring cap = state.effectFreehandMode
            ? std::format(L"{} · {}px",
                          tools3000::core::trWCstrFor(zh, L"笔刷粗细", L"Brush Width"),
                          pop.sliderValue)
            : std::format(L"{} · {}",
                          tools3000::core::trWCstrFor(zh, L"效果强度", L"Strength"),
                          pop.sliderValue);
        drawSectionCaption(pop.section1LabelY, cap);
    } else if (pop.type == StylePopoverType::EraserStyle) {
        const std::wstring cap = std::format(L"{} · {}px",
                                             tools3000::core::trWCstrFor(zh, L"橡皮擦半径", L"Eraser Radius"),
                                             pop.sliderValue);
        drawSectionCaption(pop.section1LabelY, cap);
    }

    // 4. Apple Segmented Control 统一胶囊底槽（覆盖不透明度 / 线型 / 粗细 / 圆角，彻底告别散乱灰方块）
    ComPtr<ID2D1SolidColorBrush> segTrackBg, segTrackRim, segActiveCard, segActiveShadow, segActiveRim;
    m_renderTarget->CreateSolidColorBrush(
        isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.068f)
               : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.055f),
        segTrackBg.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.085f)
               : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.065f),
        segTrackRim.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.16f) : paper,
        segActiveCard.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        isDark ? D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.24f)
               : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.085f),
        segActiveShadow.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.20f)
               : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.10f),
        segActiveRim.GetAddressOf());

    auto drawSegmentedTrackForKind = [&](StylePopoverHitKind kind) {
        D2D1_RECT_F tr{};
        bool found = false;
        for (const auto& item : pop.hitItems) {
            if (item.kind != kind) continue;
            if (!found) {
                tr = item.rect;
                found = true;
            } else {
                tr.left = (std::min)(tr.left, item.rect.left);
                tr.top = (std::min)(tr.top, item.rect.top);
                tr.right = (std::max)(tr.right, item.rect.right);
                tr.bottom = (std::max)(tr.bottom, item.rect.bottom);
            }
        }
        if (found && tr.right > tr.left) {
            const auto padded = D2D1::RectF(tr.left - 1.5f * scale, tr.top - 1.0f * scale,
                                            tr.right + 1.5f * scale, tr.bottom + 1.0f * scale);
            const auto rr = D2D1::RoundedRect(padded, 8.0f * scale, 8.0f * scale);
            if (segTrackBg) m_renderTarget->FillRoundedRectangle(rr, segTrackBg.Get());
            if (segTrackRim) m_renderTarget->DrawRoundedRectangle(rr, segTrackRim.Get(), 0.75f * scale);
        }
    };
    drawSegmentedTrackForKind(StylePopoverHitKind::OpacityOption);
    drawSegmentedTrackForKind(StylePopoverHitKind::LineStyleOption);
    drawSegmentedTrackForKind(StylePopoverHitKind::WidthOption);
    drawSegmentedTrackForKind(StylePopoverHitKind::RadiusOption);

    // 预统计 WidthOption 总档位数，用于渲染大小平滑渐变实心圆点
    int widthOptionCount = 0;
    for (const auto& item : pop.hitItems) {
        if (item.kind == StylePopoverHitKind::WidthOption) {
            ++widthOptionCount;
        }
    }
    int widthOptionOrdinal = 0;

    ComPtr<ID2D1SolidColorBrush> swatch;
    m_renderTarget->CreateSolidColorBrush(pal.primaryText, &swatch);
    for (int i = 0; i < static_cast<int>(pop.hitItems.size()); ++i) {
        const auto& it = pop.hitItems[i];
        if (it.kind == StylePopoverHitKind::EnableSwitch) continue;

        const bool isHovered = (i == pop.hoveredHitIndex) ||
            (state.currentCursor.x >= it.rect.left && state.currentCursor.x <= it.rect.right &&
             state.currentCursor.y >= it.rect.top && state.currentCursor.y <= it.rect.bottom);

        if (it.kind == StylePopoverHitKind::ColorSwatch || it.kind == StylePopoverHitKind::AutoColor ||
            it.kind == StylePopoverHitKind::CustomColor) {
            if (!swatch) continue;
            const float cx = (it.rect.left + it.rect.right) * 0.5f;
            const float cy = (it.rect.top + it.rect.bottom) * 0.5f;
            // Figma / Apple 同心留白聚焦环减法美学：选中时色点本体优雅内收，与外聚焦环形成清爽留白呼吸带，彻底告别拥挤大白勾
            const float r = (it.isSelected ? 7.9f : (isHovered ? 10.4f : 9.8f)) * scale;
            const auto dot = D2D1::Ellipse({cx, cy}, r, r);
            const auto color = D2D1::ColorF(it.color.r / 255.0f, it.color.g / 255.0f, it.color.b / 255.0f, 1.0f);
            const float perceptualLuma = 0.299f * color.r + 0.587f * color.g + 0.114f * color.b;

            if (it.kind == StylePopoverHitKind::CustomColor) {
                if (it.isSelected) {
                    swatch->SetColor(color);
                    m_renderTarget->FillEllipse(dot, swatch.Get());
                    if (perceptualLuma > 0.88f) {
                        swatch->SetColor(isDark ? D2D1::ColorF(203.0f / 255.0f, 213.0f / 255.0f, 225.0f / 255.0f, 0.45f)
                                                : D2D1::ColorF(148.0f / 255.0f, 163.0f / 255.0f, 184.0f / 255.0f, 0.65f));
                        m_renderTarget->DrawEllipse(dot, swatch.Get(), 1.0f * scale);
                    }
                    swatch->SetColor(perceptualLuma > 0.72f
                        ? D2D1::ColorF(0x1E293Bu, 0.90f)
                        : D2D1::ColorF(0xFFFFFFu, 0.96f));
                    const float h = 3.2f * scale;
                    m_renderTarget->DrawLine({cx - h, cy}, {cx + h, cy}, swatch.Get(), 1.2f * scale);
                    m_renderTarget->DrawLine({cx, cy - h}, {cx, cy + h}, swatch.Get(), 1.2f * scale);
                } else {
                    // 未激活自定义色：柔和微晶圆底 + 6 段精致彩虹细环 + 中央细 `+`（Apple Color Picker 质感）
                    swatch->SetColor(isDark
                        ? D2D1::ColorF(1.0f, 1.0f, 1.0f, isHovered ? 0.12f : 0.065f)
                        : D2D1::ColorF(1.0f, 1.0f, 1.0f, isHovered ? 0.96f : 0.82f));
                    m_renderTarget->FillEllipse(dot, swatch.Get());

                    if (m_d2dFactory) {
                        static constexpr D2D1_COLOR_F kRainbowSegs[6] = {
                            { 239.0f / 255.0f,  68.0f / 255.0f,  68.0f / 255.0f, 0.88f },
                            { 249.0f / 255.0f, 115.0f / 255.0f,  22.0f / 255.0f, 0.88f },
                            { 245.0f / 255.0f, 158.0f / 255.0f,  11.0f / 255.0f, 0.88f },
                            {  16.0f / 255.0f, 185.0f / 255.0f, 129.0f / 255.0f, 0.88f },
                            {  59.0f / 255.0f, 130.0f / 255.0f, 246.0f / 255.0f, 0.88f },
                            { 139.0f / 255.0f,  92.0f / 255.0f, 246.0f / 255.0f, 0.88f },
                        };
                        const float arcR = r - 0.55f * scale;
                        constexpr float kTwoPi = 6.28318530718f;
                        const float segSpan = kTwoPi / 6.0f;
                        for (int sIdx = 0; sIdx < 6; ++sIdx) {
                            const float a0 = -1.5707963f + static_cast<float>(sIdx) * segSpan;
                            const float a1 = a0 + segSpan + 0.04f;
                            ComPtr<ID2D1PathGeometry> arcGeo;
                            if (SUCCEEDED(m_d2dFactory->CreatePathGeometry(arcGeo.GetAddressOf())) && arcGeo) {
                                ComPtr<ID2D1GeometrySink> sink;
                                if (SUCCEEDED(arcGeo->Open(sink.GetAddressOf())) && sink) {
                                    sink->BeginFigure(D2D1::Point2F(cx + std::cos(a0) * arcR, cy + std::sin(a0) * arcR),
                                                      D2D1_FIGURE_BEGIN_HOLLOW);
                                    sink->AddArc(D2D1::ArcSegment(
                                        D2D1::Point2F(cx + std::cos(a1) * arcR, cy + std::sin(a1) * arcR),
                                        D2D1::SizeF(arcR, arcR),
                                        0.0f,
                                        D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                        D2D1_ARC_SIZE_SMALL));
                                    sink->EndFigure(D2D1_FIGURE_END_OPEN);
                                    sink->Close();
                                    swatch->SetColor(kRainbowSegs[sIdx]);
                                    m_renderTarget->DrawGeometry(arcGeo.Get(), swatch.Get(), 1.55f * scale);
                                }
                            }
                        }
                    } else if (pillRimBrush) {
                        m_renderTarget->DrawEllipse(dot, pillRimBrush.Get(), 1.1f * scale);
                    }

                    swatch->SetColor(isHovered ? pal.primaryText : pal.secondaryText);
                    const float h = 3.6f * scale;
                    m_renderTarget->DrawLine({cx - h, cy}, {cx + h, cy}, swatch.Get(), 1.3f * scale);
                    m_renderTarget->DrawLine({cx, cy - h}, {cx, cy + h}, swatch.Get(), 1.3f * scale);
                }
            } else if (it.kind == StylePopoverHitKind::AutoColor) {
                swatch->SetColor(D2D1::ColorF(0xF8FAFCu));
                m_renderTarget->FillEllipse(dot, swatch.Get());
                swatch->SetColor(D2D1::ColorF(0x202633u));
                m_renderTarget->PushAxisAlignedClip({cx - r, cy - r, cx, cy + r}, D2D1_ANTIALIAS_MODE_ALIASED);
                m_renderTarget->FillEllipse(dot, swatch.Get());
                m_renderTarget->PopAxisAlignedClip();
                if (sepBrush) m_renderTarget->DrawEllipse(dot, sepBrush.Get(), 1.0f * scale);
                if (m_hudBadgeFormat && activeTextBrush) {
                    TextFormatScope sc(m_hudBadgeFormat.Get(), DWRITE_TEXT_ALIGNMENT_CENTER,
                        DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
                    m_renderTarget->DrawTextW(L"A", 1, m_hudBadgeFormat.Get(), it.rect, activeTextBrush.Get());
                }
            } else {
                swatch->SetColor(color);
                m_renderTarget->FillEllipse(dot, swatch.Get());
                // 纯白/极浅色点强制绘制 1.0px 清晰冷灰内描边，彻底杜绝融进瓷白底板看不见
                if (perceptualLuma > 0.88f) {
                    swatch->SetColor(isDark
                        ? D2D1::ColorF(203.0f / 255.0f, 213.0f / 255.0f, 225.0f / 255.0f, 0.44f)
                        : D2D1::ColorF(148.0f / 255.0f, 163.0f / 255.0f, 184.0f / 255.0f, 0.65f));
                    m_renderTarget->DrawEllipse(
                        D2D1::Ellipse({cx, cy}, (std::max)(1.0f, r - 0.45f * scale), (std::max)(1.0f, r - 0.45f * scale)),
                        swatch.Get(), 1.0f * scale);
                } else if (perceptualLuma < 0.16f && isDark) {
                    swatch->SetColor(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.24f));
                    m_renderTarget->DrawEllipse(dot, swatch.Get(), 0.95f * scale);
                } else {
                    swatch->SetColor(D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, isDark ? 0.22f : 0.08f));
                    m_renderTarget->DrawEllipse(dot, swatch.Get(), 0.8f * scale);
                }
            }

            if (it.isSelected) {
                const float ring = 11.4f * scale;
                const bool colored = (it.kind != StylePopoverHitKind::AutoColor) &&
                    ((std::max)({color.r, color.g, color.b}) - (std::min)({color.r, color.g, color.b}) > 0.22f);
                D2D1_COLOR_F ringCol = pal.primaryText;
                if (colored) {
                    ringCol = color;
                } else if (perceptualLuma > 0.88f) {
                    ringCol = isDark
                        ? D2D1::ColorF(226.0f / 255.0f, 232.0f / 255.0f, 240.0f / 255.0f, 0.92f)
                        : D2D1::ColorF(71.0f / 255.0f, 85.0f / 255.0f, 105.0f / 255.0f, 0.86f);
                } else {
                    ringCol = isDark
                        ? D2D1::ColorF(226.0f / 255.0f, 232.0f / 255.0f, 240.0f / 255.0f, 0.88f)
                        : D2D1::ColorF(24.0f / 255.0f, 24.0f / 255.0f, 27.0f / 255.0f, 0.86f);
                }
                swatch->SetColor(ringCol);
                m_renderTarget->DrawEllipse(D2D1::Ellipse({cx, cy}, ring, ring), swatch.Get(), 1.65f * scale);
            } else if (isHovered) {
                const float ring = 12.1f * scale;
                swatch->SetColor(isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.34f)
                                        : D2D1::ColorF(100.0f / 255.0f, 116.0f / 255.0f, 139.0f / 255.0f, 0.42f));
                m_renderTarget->DrawEllipse(D2D1::Ellipse({cx, cy}, ring, ring), swatch.Get(), 1.0f * scale);
            }
            continue;
        }

        const bool isSegmentedKind = (it.kind == StylePopoverHitKind::OpacityOption ||
                                      it.kind == StylePopoverHitKind::LineStyleOption ||
                                      it.kind == StylePopoverHitKind::WidthOption ||
                                      it.kind == StylePopoverHitKind::RadiusOption);
        if (isSegmentedKind) {
            const auto& rc = it.rect;
            const auto inner = D2D1::RectF(rc.left + 1.5f * scale, rc.top + 1.5f * scale,
                                           rc.right - 1.5f * scale, rc.bottom - 1.5f * scale);
            const auto segRR = D2D1::RoundedRect(inner, 6.0f * scale, 6.0f * scale);
            if (it.isSelected) {
                if (segActiveShadow) {
                    const auto shRc = D2D1::RectF(inner.left, inner.top + 0.7f * scale, inner.right, inner.bottom + 0.9f * scale);
                    m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(shRc, 6.0f * scale, 6.0f * scale), segActiveShadow.Get());
                }
                if (segActiveCard) m_renderTarget->FillRoundedRectangle(segRR, segActiveCard.Get());
                if (segActiveRim) m_renderTarget->DrawRoundedRectangle(segRR, segActiveRim.Get(), 0.75f * scale);
            } else if (isHovered && hoverBgBrush) {
                m_renderTarget->FillRoundedRectangle(segRR, hoverBgBrush.Get());
            }

            ID2D1Brush* fgBrush = it.isSelected
                ? static_cast<ID2D1Brush*>(activeTextBrush ? activeTextBrush.Get() : titleBrush.Get())
                : static_cast<ID2D1Brush*>(isHovered ? (titleBrush ? titleBrush.Get() : mutedBrush.Get())
                                                     : mutedBrush.Get());

            if (it.kind == StylePopoverHitKind::LineStyleOption && fgBrush) {
                const auto ls = static_cast<LineStyle>(it.intParam);
                const auto iconId = (ls == LineStyle::Dashed) ? CaptureIconId::PropDashedLine
                                  : (ls == LineStyle::Dotted) ? CaptureIconId::PropDottedLine
                                  : (ls == LineStyle::DashDot) ? CaptureIconId::PropDashDotLine
                                  : (ls == LineStyle::Wavy) ? CaptureIconId::PropWavyLine
                                  : CaptureIconId::PropSolidLine;
                CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), iconId, inner, fgBrush, scale);
            } else if (it.kind == StylePopoverHitKind::WidthOption && fgBrush) {
                // 可视化大小渐变实心圆点（一眼直觉感知粗细，右上角同步显示精确 px 数值）
                const int idx = widthOptionOrdinal++;
                const float frac = (widthOptionCount > 1)
                    ? static_cast<float>(idx) / static_cast<float>(widthOptionCount - 1)
                    : 0.5f;
                const float dotR = (2.0f + frac * 3.9f) * scale;
                const float dcx = (inner.left + inner.right) * 0.5f;
                const float dcy = (inner.top + inner.bottom) * 0.5f;
                m_renderTarget->FillEllipse(D2D1::Ellipse(D2D1::Point2F(dcx, dcy), dotR, dotR), fgBrush);
            } else if (!it.label.empty() && m_hudBadgeFormat && fgBrush) {
                TextFormatScope sc(m_hudBadgeFormat.Get(), DWRITE_TEXT_ALIGNMENT_CENTER,
                    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
                m_renderTarget->DrawTextW(it.label.c_str(), static_cast<UINT32>(it.label.size()),
                                          m_hudBadgeFormat.Get(), inner, fgBrush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
            continue;
        }

        if (it.kind == StylePopoverHitKind::SliderTrack) {
            const float pad = 7.0f * scale;
            const float trackL = it.rect.left + pad;
            const float trackR = (std::max)(trackL + 1.0f, it.rect.right - pad);
            const float trackCy = (it.rect.top + it.rect.bottom) * 0.5f;
            const float trackH = 4.0f * scale;
            const float ratio = (pop.sliderMax > pop.sliderMin)
                ? std::clamp(static_cast<float>(pop.sliderValue - pop.sliderMin) /
                             static_cast<float>(pop.sliderMax - pop.sliderMin), 0.0f, 1.0f)
                : 0.0f;
            const float knobX = trackL + (trackR - trackL) * ratio;

            ComPtr<ID2D1SolidColorBrush> trkBg, trkFill, knobBr, knobRim;
            m_renderTarget->CreateSolidColorBrush(
                isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.16f)
                       : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.14f),
                trkBg.GetAddressOf());
            m_renderTarget->CreateSolidColorBrush(pal.accent, trkFill.GetAddressOf());
            m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f), knobBr.GetAddressOf());
            m_renderTarget->CreateSolidColorBrush(pal.accentBorder, knobRim.GetAddressOf());

            if (trkBg) {
                m_renderTarget->FillRoundedRectangle(
                    D2D1::RoundedRect(D2D1::RectF(trackL, trackCy - trackH * 0.5f, trackR, trackCy + trackH * 0.5f),
                                      trackH * 0.5f, trackH * 0.5f),
                    trkBg.Get());
            }
            if (trkFill && knobX > trackL + 0.5f) {
                m_renderTarget->FillRoundedRectangle(
                    D2D1::RoundedRect(D2D1::RectF(trackL, trackCy - trackH * 0.5f, knobX, trackCy + trackH * 0.5f),
                                      trackH * 0.5f, trackH * 0.5f),
                    trkFill.Get());
            }
            const float knobR = ((isHovered || pop.isDraggingSlider) ? 7.2f : 6.2f) * scale;
            if (knobBr) {
                m_renderTarget->FillEllipse(D2D1::Ellipse(D2D1::Point2F(knobX, trackCy), knobR, knobR), knobBr.Get());
            }
            if (knobRim) {
                m_renderTarget->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(knobX, trackCy), knobR, knobR), knobRim.Get(), 1.4f * scale);
            }
            continue;
        }

        // 其余独立胶囊选项按钮（曲线两端圆点 / 效果形态）
        const auto pillRR = D2D1::RoundedRect(it.rect, 6.5f * scale, 6.5f * scale);
        if (it.isSelected) {
            if (activeBgBrush) m_renderTarget->FillRoundedRectangle(pillRR, activeBgBrush.Get());
            if (activeRimBrush) m_renderTarget->DrawRoundedRectangle(pillRR, activeRimBrush.Get(), 1.0f * scale);
        } else {
            if (isHovered && hoverBgBrush) {
                m_renderTarget->FillRoundedRectangle(pillRR, hoverBgBrush.Get());
            } else if (pillBgBrush) {
                m_renderTarget->FillRoundedRectangle(pillRR, pillBgBrush.Get());
            }
            if (pillRimBrush) m_renderTarget->DrawRoundedRectangle(pillRR, pillRimBrush.Get(), 0.85f * scale);
        }

        ID2D1Brush* fgBrush = it.isSelected ? static_cast<ID2D1Brush*>(activeTextBrush.Get())
                                            : static_cast<ID2D1Brush*>(titleBrush.Get());
        if (it.kind == StylePopoverHitKind::CurvedDotsToggle && m_infoTextFormat && fgBrush) {
            TextFormatScope sc(m_infoTextFormat.Get(), DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
            const D2D1_RECT_F lblRc = D2D1::RectF(it.rect.left + 8.0f * scale, it.rect.top, it.rect.right - 24.0f * scale, it.rect.bottom);
            m_renderTarget->DrawText(it.label.c_str(), static_cast<UINT32>(it.label.size()),
                                     m_infoTextFormat.Get(), lblRc, fgBrush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            if (it.isSelected && activeTextBrush) {
                const float ckX = it.rect.right - 13.0f * scale;
                const float ckY = (it.rect.top + it.rect.bottom) * 0.5f;
                m_renderTarget->DrawLine(D2D1::Point2F(ckX - 3.8f * scale, ckY + 0.2f * scale),
                                         D2D1::Point2F(ckX - 1.0f * scale, ckY + 3.0f * scale), activeTextBrush.Get(), 1.8f * scale);
                m_renderTarget->DrawLine(D2D1::Point2F(ckX - 1.0f * scale, ckY + 3.0f * scale),
                                         D2D1::Point2F(ckX + 4.4f * scale, ckY - 2.8f * scale), activeTextBrush.Get(), 1.8f * scale);
            }
        } else if (!it.label.empty() && m_infoTextFormat && fgBrush) {
            TextFormatScope sc(m_infoTextFormat.Get(), DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
            m_renderTarget->DrawText(it.label.c_str(), static_cast<UINT32>(it.label.size()),
                                     m_infoTextFormat.Get(), it.rect, fgBrush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    }
}

} // namespace tools3000::capture
