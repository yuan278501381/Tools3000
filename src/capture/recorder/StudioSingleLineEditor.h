#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// StudioSingleLineEditor.h — 录屏演播室统一单行文本编辑与 DirectWrite 光标渲染原语
//
// 职责:
//   - 复用 CaptureTextEditor 的 UTF-16 代理对安全游标、选区与按词跳转逻辑（SSOT）
//   - 基于 DirectWrite IDWriteTextLayout::HitTestTextPosition / HitTestPoint 实现
//     像素级光标定位、半透明选区高亮、长文本横向平滑跟随滚动与鼠标拖选/双击全选
//   - 统一服务于 Studio 文本标注框、水印文字框与导出文件名框，彻底消除末尾拼接 L'|'
//     及硬编码 pop_back/push_back 的缺陷
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_STUDIOSINGLELINEEDITOR_H
#define TOOLS3000_CAPTURE_STUDIOSINGLELINEEDITOR_H

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include "capture/core/CaptureTextEditor.h"
#include "core/utils/WinUtils.h"

#include <d2d1.h>
#include <dwrite.h>
#include <wrl/client.h>

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <string>

namespace tools3000::capture {

struct StudioSingleLineEditState {
    size_t caret = 0;
    size_t anchor = 0;
    float scrollX = 0.0f;
    bool mouseSelecting = false;
    ULONGLONG lastBlinkTick = 0;
    D2D1_RECT_F lastTextRect{};

    void resetToEnd(const std::wstring& text) noexcept {
        caret = text.size();
        anchor = text.size();
        scrollX = 0.0f;
        mouseSelecting = false;
        lastBlinkTick = GetTickCount64();
    }

    void clampTo(const std::wstring& text) noexcept {
        caret = CaptureTextEditor::clampIndex(text, caret);
        anchor = CaptureTextEditor::clampIndex(text, anchor);
    }

    void touchBlink() noexcept {
        lastBlinkTick = GetTickCount64();
    }
};

struct StudioSingleLineKeyResult {
    bool handled = false;
    bool textChanged = false;
    bool finishEditing = false;
};

class StudioSingleLineEditor {
public:
    static bool isValidExportFileNameChar(wchar_t ch) noexcept {
        if (ch < 32 || ch == 127) return false;
        switch (ch) {
            case L'<':
            case L'>':
            case L':':
            case L'"':
            case L'/':
            case L'\\':
            case L'|':
            case L'?':
            case L'*':
                return false;
            default:
                return true;
        }
    }

    static std::wstring sanitizePastedSingleLine(const std::wstring& raw, bool sanitizeFilename) {
        std::wstring out;
        out.reserve(raw.size());
        for (wchar_t ch : raw) {
            if (ch == L'\r' || ch == L'\n' || ch == L'\t') {
                if (!sanitizeFilename && !out.empty() && out.back() != L' ') {
                    out.push_back(L' ');
                }
                continue;
            }
            if (sanitizeFilename) {
                if (isValidExportFileNameChar(ch)) {
                    out.push_back(ch);
                }
            } else if (ch >= 32 && ch != 127) {
                out.push_back(ch);
            }
        }
        return out;
    }

    static Microsoft::WRL::ComPtr<IDWriteTextLayout> buildLayout(
        IDWriteFactory* dwrite,
        IDWriteTextFormat* fmt,
        const std::wstring& text,
        float boxHeight) {
        Microsoft::WRL::ComPtr<IDWriteTextLayout> layout;
        if (!dwrite || !fmt) return layout;
        const float safeH = (std::max)(12.0f, boxHeight);
        if (SUCCEEDED(dwrite->CreateTextLayout(
                text.c_str(),
                static_cast<UINT32>(text.size()),
                fmt,
                100000.0f,
                safeH,
                layout.GetAddressOf())) && layout) {
            layout->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            layout->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
            layout->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        }
        return layout;
    }

    static float measureCaretX(IDWriteTextLayout* layout, const std::wstring& text, size_t idx) noexcept {
        if (!layout || text.empty()) return 0.0f;
        const size_t clamped = CaptureTextEditor::clampIndex(text, idx);
        FLOAT ptX = 0.0f;
        FLOAT ptY = 0.0f;
        DWRITE_HIT_TEST_METRICS metrics{};
        if (clamped >= text.size()) {
            const UINT32 lastPos = static_cast<UINT32>(CaptureTextEditor::prevClusterIndex(text, text.size()));
            if (SUCCEEDED(layout->HitTestTextPosition(lastPos, TRUE, &ptX, &ptY, &metrics))) {
                return ptX;
            }
            DWRITE_TEXT_METRICS tm{};
            if (SUCCEEDED(layout->GetMetrics(&tm))) {
                return tm.widthIncludingTrailingWhitespace;
            }
            return 0.0f;
        }
        if (SUCCEEDED(layout->HitTestTextPosition(static_cast<UINT32>(clamped), FALSE, &ptX, &ptY, &metrics))) {
            return ptX;
        }
        return 0.0f;
    }

    static size_t hitTestPointIndex(
        IDWriteTextLayout* layout,
        const std::wstring& text,
        float relX,
        float relY) noexcept {
        if (!layout || text.empty()) return 0;
        if (relX <= 0.0f) return 0;
        BOOL isTrailingHit = FALSE;
        BOOL isInside = FALSE;
        DWRITE_HIT_TEST_METRICS metrics{};
        if (FAILED(layout->HitTestPoint(relX, relY, &isTrailingHit, &isInside, &metrics))) {
            return text.size();
        }
        size_t pos = static_cast<size_t>(metrics.textPosition);
        if (isTrailingHit) {
            pos += static_cast<size_t>(metrics.length);
        }
        return CaptureTextEditor::clampIndex(text, pos);
    }

    static void ensureCaretVisible(
        IDWriteTextLayout* layout,
        const std::wstring& text,
        size_t caret,
        float viewWidth,
        float& scrollX) noexcept {
        const float safeViewW = (std::max)(8.0f, viewWidth);
        if (!layout || text.empty()) {
            scrollX = 0.0f;
            return;
        }
        DWRITE_TEXT_METRICS tm{};
        float totalW = 0.0f;
        if (SUCCEEDED(layout->GetMetrics(&tm))) {
            totalW = tm.widthIncludingTrailingWhitespace;
        }
        const float caretMargin = 6.0f;
        if (totalW + caretMargin <= safeViewW) {
            scrollX = 0.0f;
            return;
        }
        const float cx = measureCaretX(layout, text, caret);
        if (cx - scrollX < 0.0f) {
            scrollX = (std::max)(0.0f, cx - caretMargin);
        } else if (cx - scrollX > safeViewW - caretMargin) {
            scrollX = cx - (safeViewW - caretMargin);
        }
        const float maxScroll = (std::max)(0.0f, totalW - safeViewW + caretMargin * 1.5f);
        scrollX = std::clamp(scrollX, 0.0f, maxScroll);
    }

    static void renderInput(
        ID2D1RenderTarget* rt,
        ID2D1SolidColorBrush* brush,
        IDWriteFactory* dwrite,
        IDWriteTextFormat* inputFmt,
        const D2D1_RECT_F& innerRect,
        const std::wstring& text,
        const std::wstring& placeholder,
        bool isEditing,
        StudioSingleLineEditState& state,
        const D2D1_COLOR_F& textColor,
        const D2D1_COLOR_F& placeholderColor,
        const D2D1_COLOR_F& accentColor) {
        state.lastTextRect = innerRect;
        if (!rt || !brush || !dwrite || !inputFmt) return;
        const float viewW = innerRect.right - innerRect.left;
        const float viewH = innerRect.bottom - innerRect.top;
        if (viewW <= 2.0f || viewH <= 2.0f) return;

        state.clampTo(text);

        rt->PushAxisAlignedClip(innerRect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

        if (text.empty()) {
            state.scrollX = 0.0f;
            if (!placeholder.empty()) {
                auto phLayout = buildLayout(dwrite, inputFmt, placeholder, viewH);
                if (phLayout) {
                    brush->SetColor(placeholderColor);
                    rt->DrawTextLayout(D2D1::Point2F(innerRect.left, innerRect.top), phLayout.Get(), brush);
                }
            }
            if (isEditing) {
                const ULONGLONG now = GetTickCount64();
                const ULONGLONG elapsed = (now >= state.lastBlinkTick) ? (now - state.lastBlinkTick) : 0ULL;
                if (((elapsed / 520ULL) % 2ULL) == 0ULL) {
                    const float caretPadY = (std::max)(4.0f, (viewH - 16.0f) * 0.5f);
                    brush->SetColor(accentColor);
                    rt->DrawLine(
                        D2D1::Point2F(innerRect.left + 1.0f, innerRect.top + caretPadY),
                        D2D1::Point2F(innerRect.left + 1.0f, innerRect.bottom - caretPadY),
                        brush, 1.5f);
                }
            }
            rt->PopAxisAlignedClip();
            return;
        }

        auto layout = buildLayout(dwrite, inputFmt, text, viewH);
        if (!layout) {
            rt->PopAxisAlignedClip();
            return;
        }

        if (isEditing) {
            ensureCaretVisible(layout.Get(), text, state.caret, viewW, state.scrollX);
        } else {
            state.scrollX = 0.0f;
        }

        const float drawOriginX = innerRect.left - state.scrollX;

        // 1. 选区半透明强调底色
        if (isEditing && CaptureTextEditor::hasSelection(state.caret, state.anchor)) {
            const auto [selStart, selEnd] = CaptureTextEditor::normalizedRange(text, state.caret, state.anchor);
            if (selEnd > selStart) {
                const float x0 = drawOriginX + measureCaretX(layout.Get(), text, selStart);
                const float x1 = drawOriginX + measureCaretX(layout.Get(), text, selEnd);
                const float hlPadY = (std::max)(3.5f, (viewH - 18.0f) * 0.5f);
                const D2D1_RECT_F hlRect = D2D1::RectF(
                    (std::min)(x0, x1),
                    innerRect.top + hlPadY,
                    (std::max)(x0, x1),
                    innerRect.bottom - hlPadY);
                brush->SetColor(D2D1::ColorF(accentColor.r, accentColor.g, accentColor.b, 0.30f));
                rt->FillRoundedRectangle(D2D1::RoundedRect(hlRect, 2.5f, 2.5f), brush);
            }
        }

        // 2. 文本主体
        brush->SetColor(textColor);
        rt->DrawTextLayout(D2D1::Point2F(drawOriginX, innerRect.top), layout.Get(), brush);

        // 3. 精准竖线光标（支持 520ms 柔和呼吸闪烁，每次移动/按键立刻常亮复位）
        if (isEditing) {
            const ULONGLONG now = GetTickCount64();
            const ULONGLONG elapsed = (now >= state.lastBlinkTick) ? (now - state.lastBlinkTick) : 0ULL;
            if (((elapsed / 520ULL) % 2ULL) == 0ULL) {
                const float caretX = std::clamp(
                    drawOriginX + measureCaretX(layout.Get(), text, state.caret),
                    innerRect.left + 0.75f,
                    innerRect.right - 0.75f);
                const float caretPadY = (std::max)(4.0f, (viewH - 16.0f) * 0.5f);
                brush->SetColor(accentColor);
                rt->DrawLine(
                    D2D1::Point2F(caretX, innerRect.top + caretPadY),
                    D2D1::Point2F(caretX, innerRect.bottom - caretPadY),
                    brush, 1.5f);
            }
        }

        rt->PopAxisAlignedClip();
    }

    static void beginMouseDown(
        IDWriteFactory* dwrite,
        IDWriteTextFormat* inputFmt,
        const std::wstring& text,
        StudioSingleLineEditState& state,
        float lx,
        float ly,
        bool shiftDown,
        bool isDoubleClick) {
        state.clampTo(text);
        if (isDoubleClick) {
            CaptureTextEditor::selectAll(text, state.caret, state.anchor);
            state.mouseSelecting = false;
            state.touchBlink();
            return;
        }
        const float viewW = state.lastTextRect.right - state.lastTextRect.left;
        const float viewH = state.lastTextRect.bottom - state.lastTextRect.top;
        if (viewW > 2.0f && viewH > 2.0f && dwrite && inputFmt) {
            auto layout = buildLayout(dwrite, inputFmt, text, viewH);
            const float relX = (lx - state.lastTextRect.left) + state.scrollX;
            const float relY = std::clamp(ly - state.lastTextRect.top, 0.0f, viewH);
            const size_t hitIdx = hitTestPointIndex(layout.Get(), text, relX, relY);
            state.caret = hitIdx;
            if (!shiftDown) {
                state.anchor = hitIdx;
            }
            ensureCaretVisible(layout.Get(), text, state.caret, viewW, state.scrollX);
        } else {
            state.caret = text.size();
            if (!shiftDown) {
                state.anchor = state.caret;
            }
        }
        state.mouseSelecting = true;
        state.touchBlink();
    }

    static bool updateMouseDrag(
        IDWriteFactory* dwrite,
        IDWriteTextFormat* inputFmt,
        const std::wstring& text,
        StudioSingleLineEditState& state,
        float lx,
        float ly) {
        if (!state.mouseSelecting) return false;
        const float viewW = state.lastTextRect.right - state.lastTextRect.left;
        const float viewH = state.lastTextRect.bottom - state.lastTextRect.top;
        if (viewW <= 2.0f || viewH <= 2.0f || !dwrite || !inputFmt) return false;

        auto layout = buildLayout(dwrite, inputFmt, text, viewH);
        if (!layout) return false;

        // 拖出文本框左右边界时平滑推进横向滚动
        if (lx < state.lastTextRect.left) {
            state.scrollX = (std::max)(0.0f, state.scrollX - (std::min)(18.0f, state.lastTextRect.left - lx));
        } else if (lx > state.lastTextRect.right) {
            state.scrollX += (std::min)(18.0f, lx - state.lastTextRect.right);
        }

        const float relX = (lx - state.lastTextRect.left) + state.scrollX;
        const float relY = std::clamp(ly - state.lastTextRect.top, 0.0f, viewH);
        const size_t nextCaret = hitTestPointIndex(layout.Get(), text, relX, relY);
        const bool changed = (nextCaret != state.caret);
        state.caret = nextCaret;
        ensureCaretVisible(layout.Get(), text, state.caret, viewW, state.scrollX);
        state.touchBlink();
        return changed || lx < state.lastTextRect.left || lx > state.lastTextRect.right;
    }

    static StudioSingleLineKeyResult handleKeyDown(
        HWND hwnd,
        WPARAM vk,
        bool ctrlDown,
        bool shiftDown,
        std::wstring& text,
        StudioSingleLineEditState& state,
        size_t maxChars,
        bool sanitizeFilename) {
        StudioSingleLineKeyResult res{};
        state.clampTo(text);

        if (vk == VK_ESCAPE || vk == VK_RETURN) {
            state.mouseSelecting = false;
            res.handled = true;
            res.finishEditing = true;
            return res;
        }

        if (vk == VK_LEFT) {
            CaptureTextEditor::moveLeft(text, state.caret, state.anchor, shiftDown, ctrlDown);
            state.touchBlink();
            res.handled = true;
            return res;
        }
        if (vk == VK_RIGHT) {
            CaptureTextEditor::moveRight(text, state.caret, state.anchor, shiftDown, ctrlDown);
            state.touchBlink();
            res.handled = true;
            return res;
        }
        if (vk == VK_HOME) {
            CaptureTextEditor::moveHome(text, state.caret, state.anchor, shiftDown, true);
            state.touchBlink();
            res.handled = true;
            return res;
        }
        if (vk == VK_END) {
            CaptureTextEditor::moveEnd(text, state.caret, state.anchor, shiftDown, true);
            state.touchBlink();
            res.handled = true;
            return res;
        }
        if (vk == VK_DELETE) {
            res.textChanged = CaptureTextEditor::deleteForward(text, state.caret, state.anchor, ctrlDown);
            state.touchBlink();
            res.handled = true;
            return res;
        }
        if (vk == VK_BACK) {
            res.textChanged = CaptureTextEditor::backspace(text, state.caret, state.anchor, ctrlDown);
            state.touchBlink();
            res.handled = true;
            return res;
        }

        if (ctrlDown && (vk == 'A' || vk == 'a')) {
            CaptureTextEditor::selectAll(text, state.caret, state.anchor);
            state.touchBlink();
            res.handled = true;
            return res;
        }

        if (ctrlDown && (vk == 'C' || vk == 'c')) {
            const std::wstring toCopy = CaptureTextEditor::hasSelection(state.caret, state.anchor)
                ? CaptureTextEditor::selectedText(text, state.caret, state.anchor)
                : text;
            if (!toCopy.empty()) {
                tools3000::core::WinUtils::copyToClipboard(toCopy, hwnd);
            }
            res.handled = true;
            return res;
        }

        if (ctrlDown && (vk == 'X' || vk == 'x')) {
            if (CaptureTextEditor::hasSelection(state.caret, state.anchor)) {
                const std::wstring sub = CaptureTextEditor::selectedText(text, state.caret, state.anchor);
                if (!sub.empty()) {
                    tools3000::core::WinUtils::copyToClipboard(sub, hwnd);
                }
                CaptureTextEditor::insertText(text, state.caret, state.anchor, L"");
                state.touchBlink();
                res.textChanged = true;
            }
            res.handled = true;
            return res;
        }

        if (ctrlDown && (vk == 'V' || vk == 'v')) {
            std::wstring clipRaw;
            {
                tools3000::core::ScopedClipboardSession clipSession;
                if (clipSession.open(hwnd, 4, 5)) {
                    if (HANDLE hData = GetClipboardData(CF_UNICODETEXT)) {
                        if (const auto* wptr = static_cast<const wchar_t*>(GlobalLock(hData))) {
                            clipRaw = wptr;
                            GlobalUnlock(hData);
                        }
                    }
                }
            }
            std::wstring sanitized = sanitizePastedSingleLine(clipRaw, sanitizeFilename);
            if (!sanitized.empty()) {
                const auto [s, e] = CaptureTextEditor::normalizedRange(text, state.caret, state.anchor);
                const size_t baseLen = text.size() - (e - s);
                if (baseLen < maxChars) {
                    const size_t allowed = maxChars - baseLen;
                    if (sanitized.size() > allowed) {
                        sanitized.resize(allowed);
                        // 防止在 UTF-16 高代理对一半处截断
                        if (!sanitized.empty() && CaptureTextEditor::isHighSurrogateChar(sanitized.back())) {
                            sanitized.pop_back();
                        }
                    }
                    if (!sanitized.empty()) {
                        CaptureTextEditor::insertText(text, state.caret, state.anchor, sanitized);
                        state.touchBlink();
                        res.textChanged = true;
                    }
                }
            }
            res.handled = true;
            return res;
        }

        return res;
    }

    static bool handleCharInput(
        wchar_t ch,
        std::wstring& text,
        StudioSingleLineEditState& state,
        size_t maxChars,
        bool sanitizeFilename) {
        if (ch < 32 || ch == 127) {
            return false; // 控制字符（Backspace/Enter/Esc 等）统一在 handleKeyDown 中处理
        }
        if (sanitizeFilename && !isValidExportFileNameChar(ch)) {
            return false;
        }
        state.clampTo(text);
        const auto [s, e] = CaptureTextEditor::normalizedRange(text, state.caret, state.anchor);
        const size_t baseLen = text.size() - (e - s);
        if (baseLen >= maxChars) {
            return false;
        }
        CaptureTextEditor::insertText(text, state.caret, state.anchor, std::wstring(1, ch));
        state.touchBlink();
        return true;
    }
};

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_STUDIOSINGLELINEEDITOR_H
