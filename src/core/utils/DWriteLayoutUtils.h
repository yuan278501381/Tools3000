#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// DWriteLayoutUtils.h — DirectWrite 文本布局对齐隔离与悬浮气泡几何解算单一事实源
//
// 工程背景:
//   IDWriteFactory::CreateTextLayout 会隐式继承父 IDWriteTextFormat 的
//   TextAlignment / ParagraphAlignment / WordWrapping 状态。当复用已设置
//   DWRITE_PARAGRAPH_ALIGNMENT_CENTER（如按钮/底栏提示格式）或
//   DWRITE_TEXT_ALIGNMENT_CENTER（如居中徽章格式）的共享格式创建临时
//   IDWriteTextLayout 并传入较大探针盒（如 96px 高）时，DirectWrite 会将文本
//   居中推离原点 (tm.top >> 0 或 tm.left >> 0)，按自然行高绘制外框后文字直接
//   飞出气泡外（Issue #311）；同时若未按最终气泡宽收紧 SetMaxWidth，在阿拉伯语
//   RTL 模式下还会触发水平越界。
//
// 架构准则:
//   - 通用层纯净无反向依赖，供 OCR、截图、划词翻译及所有 Direct2D 原生浮层统一复用；
//   - 纯几何解算函数 computeFloatingTooltipGeometry 零 HWND 依赖，可独立数学验真；
//   - 所有共享 IDWriteTextFormat 临时改写统一使用 RAII 守卫 DWriteTextFormatScope。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_DWRITELAYOUTUTILS_H
#define TOOLS3000_CORE_UTILS_DWRITELAYOUTUTILS_H

#include <d2d1.h>
#include <dwrite.h>
#include <wrl/client.h>

#include <algorithm>
#include <cmath>
#include <string>

namespace tools3000::core {

/// DirectWrite 文本格式作用域保护 RAII：确保对齐与换行改写退出作用域后 100% 还原
struct DWriteTextFormatScope {
    IDWriteTextFormat* format = nullptr;
    DWRITE_TEXT_ALIGNMENT origText = DWRITE_TEXT_ALIGNMENT_LEADING;
    DWRITE_PARAGRAPH_ALIGNMENT origPara = DWRITE_PARAGRAPH_ALIGNMENT_CENTER;
    DWRITE_WORD_WRAPPING origWrap = DWRITE_WORD_WRAPPING_NO_WRAP;

    DWriteTextFormatScope(IDWriteTextFormat* fmt,
                          DWRITE_TEXT_ALIGNMENT text = DWRITE_TEXT_ALIGNMENT_LEADING,
                          DWRITE_PARAGRAPH_ALIGNMENT para = DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                          DWRITE_WORD_WRAPPING wrap = DWRITE_WORD_WRAPPING_NO_WRAP) noexcept
        : format(fmt) {
        if (format) {
            origText = format->GetTextAlignment();
            origPara = format->GetParagraphAlignment();
            origWrap = format->GetWordWrapping();
            format->SetTextAlignment(text);
            format->SetParagraphAlignment(para);
            format->SetWordWrapping(wrap);
        }
    }

    DWriteTextFormatScope(const DWriteTextFormatScope&) = delete;
    DWriteTextFormatScope& operator=(const DWriteTextFormatScope&) = delete;

    ~DWriteTextFormatScope() {
        if (format) {
            format->SetTextAlignment(origText);
            format->SetParagraphAlignment(origPara);
            format->SetWordWrapping(origWrap);
        }
    }
};

/// 显式锁定 IDWriteTextLayout 的三维对齐策略，彻底隔离父 IDWriteTextFormat 的状态污染
inline void normalizeTextLayoutAlignment(
    IDWriteTextLayout* layout,
    DWRITE_TEXT_ALIGNMENT textAlign = DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_PARAGRAPH_ALIGNMENT paragraphAlign = DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_WORD_WRAPPING wrapping = DWRITE_WORD_WRAPPING_WRAP) noexcept {
    if (!layout) return;
    layout->SetTextAlignment(textAlign);
    layout->SetParagraphAlignment(paragraphAlign);
    layout->SetWordWrapping(wrapping);
}

/// 测量单行文本自然宽度（隔离父格式对齐与换行，失败返回 fallbackWidth）
inline float measureSingleLineTextWidth(
    IDWriteFactory* dwriteFactory,
    IDWriteTextFormat* baseFormat,
    const std::wstring& text,
    float maxWidth,
    float maxHeight,
    float fallbackWidth = 0.0f) noexcept {
    if (!dwriteFactory || !baseFormat || text.empty()) {
        return fallbackWidth;
    }
    const float safeMaxW = (std::max)(1.0f, maxWidth);
    const float safeMaxH = (std::max)(1.0f, maxHeight);
    Microsoft::WRL::ComPtr<IDWriteTextLayout> layout;
    if (FAILED(dwriteFactory->CreateTextLayout(
            text.c_str(), static_cast<UINT32>(text.size()),
            baseFormat, safeMaxW, safeMaxH, &layout)) || !layout) {
        return fallbackWidth;
    }
    normalizeTextLayoutAlignment(
        layout.Get(),
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
        DWRITE_WORD_WRAPPING_NO_WRAP);
    DWRITE_TEXT_METRICS tm{};
    if (FAILED(layout->GetMetrics(&tm))) {
        return fallbackWidth;
    }
    return tm.widthIncludingTrailingWhitespace;
}

/// 悬浮提示气泡的几何约束契约（像素或 DIP 坐标系均可，调用方保持全字段同量纲即可）
struct FloatingTooltipLayoutSpec {
    D2D1_RECT_F anchorRect{};   // 触发气泡的锚点矩形（如微署名徽章）
    D2D1_RECT_F boundsRect{};   // 宿主安全边界（气泡水平与垂直夹紧目标区域）
    float padX = 9.0f;          // 气泡左右内边距
    float padY = 6.0f;          // 气泡上下内边距
    float minWidth = 110.0f;    // 气泡最小宽度
    float maxWidth = 360.0f;    // 气泡最大宽度（<=0 时自动采用 boundsRect 宽度）
    float minHeight = 26.0f;    // 气泡最小高度
    float maxHeight = 88.0f;    // 气泡最大高度（<=0 时自动采用 boundsRect 高度）
    float anchorGapY = 4.0f;    // 气泡与锚点间的垂直间距
    float preferredTopY = -1.0f;// 可选显式首选顶部 Y（>=0 时优先从此纵坐标向下展开）
    float widthSlack = 2.0f;    // 抵抗 DirectWrite 亚像素舍入触发误省略号的水平余量
    bool allowFlipAbove = true; // 下方空间不足且上方更宽裕时自动翻转至锚点上方
};

/// 悬浮提示气泡几何解算结果（保证文本绘制区域 100% 落于 bubbleRect 内部）
struct FloatingTooltipGeometry {
    D2D1_RECT_F bubbleRect{};    // 最终气泡外框矩形
    D2D1_RECT_F textClipRect{};  // 防止超长多行溢出的安全裁剪区（严格内嵌于 bubbleRect）
    float textInnerWidth = 1.0f; // 收紧后的文本布局最大宽
    float textInnerHeight = 1.0f;// 收紧后的文本布局最大高
    float textOriginX = 0.0f;    // DrawTextLayout 起点 X
    float textOriginY = 0.0f;    // DrawTextLayout 起点 Y
    bool flippedAbove = false;   // 是否因底部空间不足翻转至锚点上方
};

/// 纯几何解算器：按文本自然度量与宿主边界精确求解气泡矩形与文本原点
inline FloatingTooltipGeometry computeFloatingTooltipGeometry(
    float measuredTextWidth,
    float measuredTextHeight,
    const FloatingTooltipLayoutSpec& spec) noexcept {
    FloatingTooltipGeometry out{};

    const float safePadX = (std::max)(0.0f, spec.padX);
    const float safePadY = (std::max)(0.0f, spec.padY);
    const float boundsW = (std::max)(1.0f, spec.boundsRect.right - spec.boundsRect.left);
    const float boundsH = (std::max)(1.0f, spec.boundsRect.bottom - spec.boundsRect.top);

    const float effectiveMaxW = (spec.maxWidth > 0.0f)
        ? (std::min)(spec.maxWidth, boundsW)
        : boundsW;
    const float effectiveMinW = (std::min)((std::max)(1.0f, spec.minWidth), effectiveMaxW);
    const float effectiveMaxH = (spec.maxHeight > 0.0f)
        ? (std::min)(spec.maxHeight, boundsH)
        : boundsH;
    const float effectiveMinH = (std::min)((std::max)(1.0f, spec.minHeight), effectiveMaxH);

    const float safeTextW = (std::max)(0.0f, measuredTextWidth);
    const float safeTextH = (std::max)(0.0f, measuredTextHeight);
    const float slack = (std::max)(0.0f, spec.widthSlack);

    const float tipW = std::clamp(
        std::ceil(safeTextW) + safePadX * 2.0f + slack,
        effectiveMinW,
        effectiveMaxW);
    const float tipH = std::clamp(
        std::ceil(safeTextH) + safePadY * 2.0f,
        effectiveMinH,
        effectiveMaxH);

    const float minX = spec.boundsRect.left;
    const float maxX = (std::max)(minX, spec.boundsRect.right - tipW);
    const float tipX = std::clamp(spec.anchorRect.left, minX, maxX);

    const float gapY = (std::max)(0.0f, spec.anchorGapY);
    const float belowY = (spec.preferredTopY >= 0.0f)
        ? spec.preferredTopY
        : (spec.anchorRect.bottom + gapY);
    float tipY = belowY;
    bool flipped = false;

    if (spec.allowFlipAbove && (belowY + tipH > spec.boundsRect.bottom)) {
        const float aboveY = spec.anchorRect.top - gapY - tipH;
        const float availBelow = spec.boundsRect.bottom - belowY;
        const float availAbove = spec.anchorRect.top - gapY - spec.boundsRect.top;
        if (aboveY >= spec.boundsRect.top || availAbove > availBelow) {
            tipY = aboveY;
            flipped = true;
        }
    }

    const float minY = spec.boundsRect.top;
    const float maxY = (std::max)(minY, spec.boundsRect.bottom - tipH);
    tipY = std::clamp(tipY, minY, maxY);

    out.bubbleRect = D2D1::RectF(tipX, tipY, tipX + tipW, tipY + tipH);
    const float clipInsetX = (std::min)(safePadX * 0.5f, tipW * 0.25f);
    const float clipInsetY = (std::min)(safePadY * 0.5f, tipH * 0.25f);
    out.textClipRect = D2D1::RectF(
        out.bubbleRect.left + clipInsetX,
        out.bubbleRect.top + clipInsetY,
        out.bubbleRect.right - clipInsetX,
        out.bubbleRect.bottom - clipInsetY);
    out.textInnerWidth = (std::max)(1.0f, tipW - safePadX * 2.0f);
    out.textInnerHeight = (std::max)(1.0f, tipH - safePadY * 2.0f);
    out.textOriginX = out.bubbleRect.left + safePadX;
    const float clampedTextH = (std::min)(safeTextH, out.textInnerHeight);
    out.textOriginY = out.bubbleRect.top + (std::max)(0.0f, (tipH - clampedTextH) * 0.5f);
    out.flippedAbove = flipped;
    return out;
}

/// 一站式构建并收紧悬浮气泡的 DirectWrite TextLayout：
///   1. 强制重置为 LEADING + NEAR + WRAP，杜绝父格式居中对齐导致的文字掉出框外 (#311)；
///   2. 按自然度量求解气泡几何，并反向收紧 SetMaxWidth / SetMaxHeight（兼顾多行折行与 RTL）；
///   3. 二次校验最终排版高度并精确计算垂直居中原点，数学保证 0 错位、0 溢出。
inline bool prepareMeasuredTooltipLayout(
    IDWriteFactory* dwriteFactory,
    IDWriteTextFormat* baseFormat,
    const std::wstring& text,
    const FloatingTooltipLayoutSpec& spec,
    Microsoft::WRL::ComPtr<IDWriteTextLayout>& outLayout,
    FloatingTooltipGeometry& outGeometry) noexcept {
    outLayout.Reset();
    outGeometry = {};
    if (!dwriteFactory || !baseFormat || text.empty()) {
        return false;
    }

    const float safePadX = (std::max)(0.0f, spec.padX);
    const float safePadY = (std::max)(0.0f, spec.padY);
    const float boundsW = (std::max)(1.0f, spec.boundsRect.right - spec.boundsRect.left);
    const float boundsH = (std::max)(1.0f, spec.boundsRect.bottom - spec.boundsRect.top);
    const float effectiveMaxW = (spec.maxWidth > 0.0f)
        ? (std::min)(spec.maxWidth, boundsW)
        : boundsW;
    const float effectiveMaxH = (spec.maxHeight > 0.0f)
        ? (std::min)(spec.maxHeight, boundsH)
        : boundsH;

    const float probeW = (std::max)(1.0f, effectiveMaxW - safePadX * 2.0f);
    const float probeH = (std::max)(1.0f, effectiveMaxH - safePadY * 2.0f);

    Microsoft::WRL::ComPtr<IDWriteTextLayout> layout;
    if (FAILED(dwriteFactory->CreateTextLayout(
            text.c_str(), static_cast<UINT32>(text.size()),
            baseFormat, probeW, probeH, &layout)) || !layout) {
        return false;
    }

    // 关键隔离：必须在首次 GetMetrics 之前显式锁定对齐与换行，消除父格式居中偏移
    normalizeTextLayoutAlignment(
        layout.Get(),
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
        DWRITE_WORD_WRAPPING_WRAP);

    DWRITE_TEXT_METRICS tm{};
    if (FAILED(layout->GetMetrics(&tm))) {
        return false;
    }

    FloatingTooltipGeometry geom = computeFloatingTooltipGeometry(
        tm.widthIncludingTrailingWhitespace, tm.height, spec);

    // 反向收紧布局盒尺寸：确保 RTL 阅读方向与窄盒截断严格约束在气泡内部
    layout->SetMaxWidth(geom.textInnerWidth);
    layout->SetMaxHeight(geom.textInnerHeight);

    DWRITE_TEXT_METRICS finalTm{};
    if (SUCCEEDED(layout->GetMetrics(&finalTm))) {
        const float bubbleH = geom.bubbleRect.bottom - geom.bubbleRect.top;
        const float clampedH = (std::min)((std::max)(0.0f, finalTm.height), geom.textInnerHeight);
        geom.textOriginY = geom.bubbleRect.top + (std::max)(0.0f, (bubbleH - clampedH) * 0.5f);
    }

    outLayout = std::move(layout);
    outGeometry = geom;
    return true;
}

/// 在严格轴对齐裁剪区内绘制气泡文本（弥补 Direct2D DrawTextLayout 忽略 D2D1_DRAW_TEXT_OPTIONS_CLIP 的底层差异）
inline void drawMeasuredTooltipText(
    ID2D1RenderTarget* renderTarget,
    IDWriteTextLayout* layout,
    const FloatingTooltipGeometry& geom,
    ID2D1Brush* brush) noexcept {
    if (!renderTarget || !layout || !brush) return;
    const bool validClip =
        (geom.textClipRect.right > geom.textClipRect.left) &&
        (geom.textClipRect.bottom > geom.textClipRect.top);
    if (validClip) {
        renderTarget->PushAxisAlignedClip(geom.textClipRect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }
    renderTarget->DrawTextLayout(
        D2D1::Point2F(geom.textOriginX, geom.textOriginY),
        layout,
        brush,
        D2D1_DRAW_TEXT_OPTIONS_CLIP);
    if (validClip) {
        renderTarget->PopAxisAlignedClip();
    }
}

} // namespace tools3000::core

#endif // TOOLS3000_CORE_UTILS_DWRITELAYOUTUTILS_H
