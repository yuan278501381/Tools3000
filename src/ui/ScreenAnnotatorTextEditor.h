#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ScreenAnnotatorTextEditor.h — 屏幕画布文本备注纯逻辑编辑引擎 (SSOT)
//
// 职责:
//   1. Header-Only 零 Win32 窗口副作用，供画布运行时交互与离线单元测试共享；
//   2. 提供完整的 UTF-16 光标、划词选区、插字、多行换行、按词删除、Home/End、
//      上下行跳转、Ctrl+A 全选、IME 未上屏组合串拼接与空文本校验；
//   3. 提供高反差矢量描边色智能计算（深邃曜石黑 #0F172A 与暗色自动纯白反色）。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_SCREENANNOTATORTEXTEDITOR_H
#define TOOLS3000_UI_SCREENANNOTATORTEXTEDITOR_H

#include "ui/ScreenAnnotatorTypes.h"

#include <algorithm>
#include <cwctype>
#include <string>
#include <string_view>
#include <utility>

namespace tools3000::ui::annotator_text {

inline constexpr size_t kMaxAnnotatorTextChars = 2000;

struct SelectionRange {
    size_t start = 0;
    size_t end = 0;

    constexpr bool empty() const noexcept { return start >= end; }
    constexpr size_t length() const noexcept { return (end > start) ? (end - start) : 0; }
};

struct CompositionDisplaySnapshot {
    std::wstring displayText;
    size_t compStart = 0;
    size_t compLength = 0;
    size_t caretPos = 0;
};

inline bool isLowSurrogate(wchar_t ch) noexcept {
    return ch >= 0xDC00 && ch <= 0xDFFF;
}

inline bool isHighSurrogate(wchar_t ch) noexcept {
    return ch >= 0xD800 && ch <= 0xDBFF;
}

inline size_t clampIndex(const std::wstring& text, size_t idx) noexcept {
    return (std::min)(idx, text.size());
}

inline size_t prevCodePointIndex(const std::wstring& text, size_t pos) noexcept {
    pos = clampIndex(text, pos);
    if (pos == 0) return 0;
    --pos;
    if (pos > 0 && isLowSurrogate(text[pos]) && isHighSurrogate(text[pos - 1])) {
        --pos;
    }
    return pos;
}

inline size_t nextCodePointIndex(const std::wstring& text, size_t pos) noexcept {
    pos = clampIndex(text, pos);
    if (pos >= text.size()) return text.size();
    if (isHighSurrogate(text[pos]) && pos + 1 < text.size() && isLowSurrogate(text[pos + 1])) {
        return pos + 2;
    }
    return pos + 1;
}

inline bool isWordChar(wchar_t ch) noexcept {
    return std::iswalnum(static_cast<wint_t>(ch)) != 0 || ch == L'_' || ch >= 0x4E00;
}

inline size_t prevWordBoundary(const std::wstring& text, size_t pos) noexcept {
    pos = clampIndex(text, pos);
    while (pos > 0 && (text[pos - 1] == L' ' || text[pos - 1] == L'\t')) {
        --pos;
    }
    if (pos == 0) return 0;
    if (text[pos - 1] == L'\n') return pos - 1;
    const bool word = isWordChar(text[pos - 1]);
    while (pos > 0 && text[pos - 1] != L'\n' && text[pos - 1] != L' ' && text[pos - 1] != L'\t' &&
           isWordChar(text[pos - 1]) == word) {
        pos = prevCodePointIndex(text, pos);
    }
    return pos;
}

inline size_t nextWordBoundary(const std::wstring& text, size_t pos) noexcept {
    pos = clampIndex(text, pos);
    const size_t n = text.size();
    while (pos < n && (text[pos] == L' ' || text[pos] == L'\t')) {
        ++pos;
    }
    if (pos >= n) return n;
    if (text[pos] == L'\n') return pos + 1;
    const bool word = isWordChar(text[pos]);
    while (pos < n && text[pos] != L'\n' && text[pos] != L' ' && text[pos] != L'\t' &&
           isWordChar(text[pos]) == word) {
        pos = nextCodePointIndex(text, pos);
    }
    return pos;
}

inline SelectionRange selectionRange(const std::wstring& text, size_t caret, size_t anchor) noexcept {
    const size_t c = clampIndex(text, caret);
    const size_t a = clampIndex(text, anchor);
    return (c <= a) ? SelectionRange{c, a} : SelectionRange{a, c};
}

inline bool hasSelection(size_t caret, size_t anchor) noexcept {
    return caret != anchor;
}

inline std::wstring selectedText(const std::wstring& text, size_t caret, size_t anchor) {
    const auto r = selectionRange(text, caret, anchor);
    if (r.empty()) return {};
    return text.substr(r.start, r.length());
}

inline std::wstring normalizeNewlines(std::wstring_view raw) {
    std::wstring out;
    out.reserve(raw.size());
    for (size_t i = 0; i < raw.size(); ++i) {
        const wchar_t ch = raw[i];
        if (ch == L'\r') {
            if (i + 1 < raw.size() && raw[i + 1] == L'\n') {
                ++i;
            }
            out.push_back(L'\n');
        } else if (ch == L'\n' || ch == L'\t' || ch >= 0x20) {
            out.push_back(ch);
        }
    }
    return out;
}

inline bool deleteSelectionIfAny(std::wstring& text, size_t& caret, size_t& anchor) {
    const auto r = selectionRange(text, caret, anchor);
    if (r.empty()) return false;
    text.erase(r.start, r.length());
    caret = anchor = r.start;
    return true;
}

inline bool insertText(std::wstring& text, size_t& caret, size_t& anchor, std::wstring_view rawInsert) {
    const std::wstring clean = normalizeNewlines(rawInsert);
    const auto r = selectionRange(text, caret, anchor);
    const size_t remaining = (text.size() >= r.length() && text.size() - r.length() < kMaxAnnotatorTextChars)
        ? (kMaxAnnotatorTextChars - (text.size() - r.length()))
        : 0;
    if (clean.empty() && r.empty()) return false;
    const std::wstring clipped = (clean.size() > remaining) ? clean.substr(0, remaining) : clean;
    if (clipped.empty() && r.empty()) return false;
    text.replace(r.start, r.length(), clipped);
    caret = anchor = r.start + clipped.size();
    return true;
}

inline bool backspace(std::wstring& text, size_t& caret, size_t& anchor, bool wholeWord = false) {
    if (deleteSelectionIfAny(text, caret, anchor)) return true;
    caret = clampIndex(text, caret);
    if (caret == 0) {
        anchor = 0;
        return false;
    }
    const size_t delStart = wholeWord ? prevWordBoundary(text, caret) : prevCodePointIndex(text, caret);
    text.erase(delStart, caret - delStart);
    caret = anchor = delStart;
    return true;
}

inline bool deleteForward(std::wstring& text, size_t& caret, size_t& anchor, bool wholeWord = false) {
    if (deleteSelectionIfAny(text, caret, anchor)) return true;
    caret = clampIndex(text, caret);
    if (caret >= text.size()) {
        anchor = text.size();
        return false;
    }
    const size_t delEnd = wholeWord ? nextWordBoundary(text, caret) : nextCodePointIndex(text, caret);
    text.erase(caret, delEnd - caret);
    anchor = caret;
    return true;
}

inline void selectAll(const std::wstring& text, size_t& caret, size_t& anchor) noexcept {
    anchor = 0;
    caret = text.size();
}

inline void moveCaretHorizontal(const std::wstring& text,
                                size_t& caret,
                                size_t& anchor,
                                int direction,
                                bool extendSelection,
                                bool wholeWord = false) noexcept {
    caret = clampIndex(text, caret);
    anchor = clampIndex(text, anchor);
    if (!extendSelection && hasSelection(caret, anchor)) {
        const auto r = selectionRange(text, caret, anchor);
        caret = anchor = (direction < 0) ? r.start : r.end;
        return;
    }
    if (direction < 0) {
        caret = wholeWord ? prevWordBoundary(text, caret) : prevCodePointIndex(text, caret);
    } else if (direction > 0) {
        caret = wholeWord ? nextWordBoundary(text, caret) : nextCodePointIndex(text, caret);
    }
    if (!extendSelection) {
        anchor = caret;
    }
}

inline void moveCaretLineBoundary(const std::wstring& text,
                                  size_t& caret,
                                  size_t& anchor,
                                  bool toEnd,
                                  bool extendSelection) noexcept {
    caret = clampIndex(text, caret);
    anchor = clampIndex(text, anchor);
    if (!toEnd) {
        size_t pos = caret;
        while (pos > 0 && text[pos - 1] != L'\n') --pos;
        caret = pos;
    } else {
        size_t pos = caret;
        while (pos < text.size() && text[pos] != L'\n') ++pos;
        caret = pos;
    }
    if (!extendSelection) {
        anchor = caret;
    }
}

inline void moveCaretVertical(const std::wstring& text,
                              size_t& caret,
                              size_t& anchor,
                              int lineDelta,
                              bool extendSelection) noexcept {
    caret = clampIndex(text, caret);
    anchor = clampIndex(text, anchor);

    size_t lineStart = caret;
    while (lineStart > 0 && text[lineStart - 1] != L'\n') --lineStart;
    size_t lineEnd = caret;
    while (lineEnd < text.size() && text[lineEnd] != L'\n') ++lineEnd;
    const size_t col = caret - lineStart;

    if (lineDelta < 0) {
        if (lineStart == 0) {
            caret = 0;
        } else {
            const size_t prevLineEnd = lineStart - 1;
            size_t prevLineStart = prevLineEnd;
            while (prevLineStart > 0 && text[prevLineStart - 1] != L'\n') --prevLineStart;
            caret = prevLineStart + (std::min)(col, prevLineEnd - prevLineStart);
        }
    } else if (lineDelta > 0) {
        if (lineEnd >= text.size()) {
            caret = text.size();
        } else {
            const size_t nextLineStart = lineEnd + 1;
            size_t nextLineEnd = nextLineStart;
            while (nextLineEnd < text.size() && text[nextLineEnd] != L'\n') ++nextLineEnd;
            caret = nextLineStart + (std::min)(col, nextLineEnd - nextLineStart);
        }
    }

    if (!extendSelection) {
        anchor = caret;
    }
}

inline bool isWhitespaceOnly(std::wstring_view text) noexcept {
    for (wchar_t ch : text) {
        if (ch != L' ' && ch != L'\t' && ch != L'\r' && ch != L'\n') {
            return false;
        }
    }
    return true;
}

/// 生成包含未上屏 IME 组合串的渲染文本快照（有选区时临时以组合串替换选区展示）
inline CompositionDisplaySnapshot buildCompositionDisplay(const std::wstring& text,
                                                          size_t caret,
                                                          size_t anchor,
                                                          std::wstring_view imeCompStr) {
    CompositionDisplaySnapshot snap{};
    const auto r = selectionRange(text, caret, anchor);
    if (imeCompStr.empty()) {
        snap.displayText = text;
        snap.compStart = clampIndex(text, caret);
        snap.compLength = 0;
        snap.caretPos = snap.compStart;
        return snap;
    }
    snap.displayText.reserve(text.size() - r.length() + imeCompStr.size());
    snap.displayText.append(text, 0, r.start);
    snap.displayText.append(imeCompStr);
    snap.displayText.append(text, r.end, text.size() - r.end);
    snap.compStart = r.start;
    snap.compLength = imeCompStr.size();
    snap.caretPos = r.start + imeCompStr.size();
    return snap;
}

/// 智能高反差矢量描边色：
/// 针对 6 款高对比演示色（含纯白/荧光黄/红/蓝/绿/橙）统一搭配深邃曜石黑 #0F172A，
/// 若未来传入极暗文字色（相对亮度 < 0.14），自动反色为纯白 #FFFFFF 保障任意屏底清晰可读。
inline AnnotatorColorF resolveHighContrastOutlineColor(const AnnotatorColorF& fill) noexcept {
    const float luma = 0.2126f * fill.r + 0.7152f * fill.g + 0.0722f * fill.b;
    if (luma < 0.14f) {
        return AnnotatorColorF{1.0f, 1.0f, 1.0f, 0.96f};
    }
    return AnnotatorColorF{15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.94f};
}

}  // namespace tools3000::ui::annotator_text

#endif  // TOOLS3000_UI_SCREENANNOTATORTEXTEDITOR_H
