#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// OcrResultWindowTextEditingImpl.h — OcrResultWindow 文本编辑、选区与行号整行操作实现片段
//
// 仅由 src/ocr/OcrResultWindow.cpp 单一编译单元包含，拆分核心文本编辑/撤销重做/
// 字符选区/行号整行选中与顺延删行逻辑，防止 OcrResultWindow.cpp 突破单文件行数棘轮。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_OCR_RESULT_WINDOW_IMPL_UNIT
#error "OcrResultWindowTextEditingImpl.h must only be included by OcrResultWindow.cpp"
#endif

namespace tools3000::ocr {

bool OcrResultWindow::undoEdit() {
    if (m_isLoadingState || !m_document.undo()) return false;
    const bool wasRowSelected = hasRowSelection();
    const int prevRowAnchor = m_selectedRowAnchor;
    rebuildTextLayout();
    if (wasRowSelected && !m_lines.empty()) {
        const int clamped = std::clamp(prevRowAnchor, 0, static_cast<int>(m_lines.size()) - 1);
        m_selectedRowAnchor = clamped;
        m_selectedRowEnd = clamped;
        scrollTextLineIntoView(clamped);
    } else if (!m_lines.empty() && m_selCaret.isValid()) {
        m_selCaret.line = std::clamp(m_selCaret.line, 0, static_cast<int>(m_lines.size()) - 1);
        m_selCaret.offset = (std::min)(m_selCaret.offset, static_cast<UINT32>(m_lines[m_selCaret.line].text.size()));
        m_selAnchor = m_selCaret;
    } else {
        clearSelection();
    }
    const bool zh = tools3000::core::isUiLanguageChinese();
    setTransientNotice(tools3000::core::trWCstrFor(zh, L"已撤销", L"Undone"), 1400ULL);
    return true;
}

bool OcrResultWindow::redoEdit() {
    if (m_isLoadingState || !m_document.redo()) return false;
    const bool wasRowSelected = hasRowSelection();
    const int prevRowAnchor = m_selectedRowAnchor;
    rebuildTextLayout();
    if (wasRowSelected && !m_lines.empty()) {
        const int clamped = std::clamp(prevRowAnchor, 0, static_cast<int>(m_lines.size()) - 1);
        m_selectedRowAnchor = clamped;
        m_selectedRowEnd = clamped;
        scrollTextLineIntoView(clamped);
    } else if (!m_lines.empty() && m_selCaret.isValid()) {
        m_selCaret.line = std::clamp(m_selCaret.line, 0, static_cast<int>(m_lines.size()) - 1);
        m_selCaret.offset = (std::min)(m_selCaret.offset, static_cast<UINT32>(m_lines[m_selCaret.line].text.size()));
        m_selAnchor = m_selCaret;
    } else {
        clearSelection();
    }
    const bool zh = tools3000::core::isUiLanguageChinese();
    setTransientNotice(tools3000::core::trWCstrFor(zh, L"已重做", L"Redone"), 1400ULL);
    return true;
}

bool OcrResultWindow::restoreOriginalText() {
    if (m_isLoadingState) return false;
    const bool zh = tools3000::core::isUiLanguageChinese();
    if (!m_document.restoreOriginal()) {
        setTransientNotice(tools3000::core::trWCstrFor(zh, L"当前已是原始识别文本", L"Already original text"), 1600ULL);
        return false;
    }
    clearSelection();
    rebuildTextLayout();
    setTransientNotice(tools3000::core::trWCstrFor(zh, L"已还原原文", L"Restored original"), 1800ULL);
    return true;
}

std::string OcrResultWindow::formatActiveMergedModeForSelection(const std::string& rawUtf8) const {
    if (!m_document.isMergeParagraphsEnabled() || rawUtf8.empty() || rawUtf8.find('\n') == std::string::npos) {
        return rawUtf8;
    }
    const std::string_view effectiveMode =
        (m_document.defaultLineBreakMode() == OcrEngine::kLineBreakModeSingleLine)
            ? std::string_view(OcrEngine::kLineBreakModeSingleLine)
            : std::string_view(OcrEngine::kLineBreakModeSmartMerge);
    return OcrEngine::formatTextForLineBreakModeUtf8(rawUtf8, effectiveMode);
}

void OcrResultWindow::setMergeParagraphs(bool enabled) {
    if (m_isLoadingState || m_document.isMergeParagraphsEnabled() == enabled) return;
    if (!m_document.setMergeParagraphs(enabled)) return;
    m_hoverLineIndex = m_hoverLineCopyBtn = m_pressedLineCopyBtn = m_copiedLineIndex = -1;
    m_scrollY = 0.0f;
    clearSelection();
    rebuildTextLayout();
    if (m_hwnd && IsWindowVisible(m_hwnd)) {
        render();
    }
}

void OcrResultWindow::moveCaretVertical(int lineDelta, bool extendSelection) {
    if (m_lines.empty() || (!m_hasCaret && !hasSelection())) return;
    TextPosition basePos = m_selCaret;
    if (!extendSelection && hasSelection()) {
        basePos = (lineDelta < 0)
            ? ((m_selAnchor < m_selCaret) ? m_selAnchor : m_selCaret)
            : ((m_selAnchor < m_selCaret) ? m_selCaret : m_selAnchor);
    }
    const int maxLine = static_cast<int>(m_lines.size()) - 1;
    const int curLine = std::clamp(basePos.line, 0, maxLine);
    const int targetLine = std::clamp(curLine + lineDelta, 0, maxLine);
    UINT32 curOff = (std::min)(basePos.offset, static_cast<UINT32>(m_lines[curLine].text.size()));

    UINT32 targetOff = (std::min)(curOff, static_cast<UINT32>(m_lines[targetLine].text.size()));
    if (targetLine != curLine && m_lines[curLine].layout && m_lines[targetLine].layout) {
        FLOAT cx = 0.0f;
        FLOAT cy = 0.0f;
        DWRITE_HIT_TEST_METRICS cm{};
        if (SUCCEEDED(m_lines[curLine].layout->HitTestTextPosition(curOff, FALSE, &cx, &cy, &cm))) {
            BOOL isTrailing = FALSE;
            BOOL isInside = FALSE;
            DWRITE_HIT_TEST_METRICS tm{};
            const float probeY = (lineDelta < 0) ? (std::max)(0.0f, m_lines[targetLine].height - 8.0f * m_scale) : 2.0f;
            if (SUCCEEDED(m_lines[targetLine].layout->HitTestPoint(cx, probeY, &isTrailing, &isInside, &tm))) {
                targetOff = (std::min)(
                    tm.textPosition + (isTrailing ? tm.length : 0u),
                    static_cast<UINT32>(m_lines[targetLine].text.size()));
            }
        }
    }

    m_selCaret = {targetLine, targetOff};
    if (!extendSelection) m_selAnchor = m_selCaret;
    m_hasCaret = true;
    syncImeState(false);
    scrollTextLineIntoView(targetLine);
    render();
}

void OcrResultWindow::moveCaretLineEdge(bool toEnd, bool extendSelection) {
    if (m_lines.empty() || (!m_hasCaret && !hasSelection())) return;
    const int curLine = std::clamp(m_selCaret.line, 0, static_cast<int>(m_lines.size()) - 1);
    const UINT32 edgeOff = toEnd ? static_cast<UINT32>(m_lines[curLine].text.size()) : 0u;
    m_selCaret = {curLine, edgeOff};
    if (!extendSelection) m_selAnchor = m_selCaret;
    m_hasCaret = true;
    syncImeState(false);
    scrollTextLineIntoView(curLine);
    render();
}

std::string OcrResultWindow::selectAndCopyWordAt(TextPosition pos) {
    if (m_lines.empty() || !pos.isValid()) return {};
    const int lineIdx = std::clamp(pos.line, 0, static_cast<int>(m_lines.size()) - 1);
    const std::wstring& lineStr = m_lines[lineIdx].text;
    if (lineStr.empty()) return {};

    size_t pivot = (std::min)(static_cast<size_t>(pos.offset), lineStr.size() - 1);
    if (classifyWordChar(lineStr[pivot]) == 0 && pivot > 0 && classifyWordChar(lineStr[pivot - 1]) != 0) {
        --pivot;
    }
    const int cls = classifyWordChar(lineStr[pivot]);
    if (cls == 0) return {};

    size_t wStart = pivot;
    while (wStart > 0 && classifyWordChar(lineStr[wStart - 1]) == cls) {
        --wStart;
    }
    size_t wEnd = pivot + 1;
    while (wEnd < lineStr.size() && classifyWordChar(lineStr[wEnd]) == cls) {
        ++wEnd;
    }
    // 剔除西文词块首尾多余句点
    if (cls == 1) {
        while (wStart < wEnd && lineStr[wStart] == L'.') ++wStart;
        while (wEnd > wStart && lineStr[wEnd - 1] == L'.') --wEnd;
        if (wStart >= wEnd) {
            wStart = pivot;
            wEnd = pivot + 1;
        }
    }

    clearRowSelection();
    m_selAnchor = {lineIdx, static_cast<UINT32>(wStart)};
    m_selCaret = {lineIdx, static_cast<UINT32>(wEnd)};
    m_hasCaret = true;
    m_isSelectingText = false;
    syncImeState(false);

    const std::string wordUtf8 = selectedTextUtf8();
    if (!wordUtf8.empty()) {
        m_copySucceeded = tools3000::core::WinUtils::copyToClipboard(wordUtf8);
        m_copiedLineIndex = -1;
        m_copiedSelection = false;
        m_copiedWord = true;
        m_copiedTime = GetTickCount64();
        if (m_hwnd) SetTimer(m_hwnd, CopyStateTimerId, CopyStateDurationMs, nullptr);
    }
    if (m_hwnd && IsWindowVisible(m_hwnd)) {
        render();
    }
    return wordUtf8;
}

void OcrResultWindow::insertTextAtCaret(const std::wstring& text) {
    if (m_isLoadingState || text.empty()) return;
    clearRowSelection();
    const auto outcome = m_document.insertText(
        {m_selAnchor.line, m_selAnchor.offset},
        {m_selCaret.line, m_selCaret.offset},
        text);
    if (!outcome.changed) return;
    m_selAnchor = {outcome.newAnchor.line, outcome.newAnchor.offset};
    m_selCaret = {outcome.newCaret.line, outcome.newCaret.offset};
    m_hasCaret = true;
    syncImeState(false);
    rebuildTextLayout();
    scrollTextLineIntoView(m_selCaret.line);
    if (m_hwnd && IsWindowVisible(m_hwnd)) render();
}

void OcrResultWindow::deleteBackwardAtCaret() {
    if (m_isLoadingState || !m_selCaret.isValid()) return;
    const auto outcome = m_document.deleteBackward(
        {m_selAnchor.line, m_selAnchor.offset},
        {m_selCaret.line, m_selCaret.offset});
    if (!outcome.changed) return;
    m_selAnchor = {outcome.newAnchor.line, outcome.newAnchor.offset};
    m_selCaret = {outcome.newCaret.line, outcome.newCaret.offset};
    m_hasCaret = true;
    syncImeState(false);
    rebuildTextLayout();
    scrollTextLineIntoView(m_selCaret.line);
    if (m_hwnd && IsWindowVisible(m_hwnd)) render();
}

void OcrResultWindow::deleteForwardAtCaret() {
    if (m_isLoadingState || !m_selCaret.isValid()) return;
    const auto outcome = m_document.deleteForward(
        {m_selAnchor.line, m_selAnchor.offset},
        {m_selCaret.line, m_selCaret.offset});
    if (!outcome.changed) return;
    m_selAnchor = {outcome.newAnchor.line, outcome.newAnchor.offset};
    m_selCaret = {outcome.newCaret.line, outcome.newCaret.offset};
    m_hasCaret = true;
    syncImeState(false);
    rebuildTextLayout();
    scrollTextLineIntoView(m_selCaret.line);
    if (m_hwnd && IsWindowVisible(m_hwnd)) render();
}

bool OcrResultWindow::hasSelection() const noexcept {
    return m_selAnchor.isValid() && m_selCaret.isValid() && m_selAnchor != m_selCaret && !m_lines.empty();
}

std::string OcrResultWindow::selectedTextUtf8() const {
    if (!hasSelection()) return {};
    TextPosition start = (m_selAnchor < m_selCaret) ? m_selAnchor : m_selCaret;
    TextPosition end = (m_selAnchor < m_selCaret) ? m_selCaret : m_selAnchor;

    const int maxLine = static_cast<int>(m_lines.size()) - 1;
    start.line = std::clamp(start.line, 0, maxLine);
    end.line = std::clamp(end.line, 0, maxLine);
    start.offset = (std::min)(start.offset, static_cast<UINT32>(m_lines[start.line].text.size()));
    end.offset = (std::min)(end.offset, static_cast<UINT32>(m_lines[end.line].text.size()));

    std::wstring selectedWide;
    if (start.line == end.line) {
        if (end.offset > start.offset) {
            selectedWide = m_lines[start.line].text.substr(start.offset, end.offset - start.offset);
        }
    } else {
        for (int i = start.line; i <= end.line; ++i) {
            if (i > start.line) selectedWide += L"\r\n";
            const auto& lineText = m_lines[i].text;
            if (i == start.line) {
                selectedWide += lineText.substr(start.offset);
            } else if (i == end.line) {
                selectedWide += lineText.substr(0, end.offset);
            } else {
                selectedWide += lineText;
            }
        }
    }
    return tools3000::core::WinUtils::wstringToUtf8(selectedWide);
}

void OcrResultWindow::setSelectionRange(TextPosition anchor, TextPosition caret) {
    if (m_lines.empty()) {
        clearSelection();
        return;
    }
    clearRowSelection();
    const int maxLine = static_cast<int>(m_lines.size()) - 1;
    anchor.line = std::clamp(anchor.line, 0, maxLine);
    caret.line = std::clamp(caret.line, 0, maxLine);
    anchor.offset = (std::min)(anchor.offset, static_cast<UINT32>(m_lines[anchor.line].text.size()));
    caret.offset = (std::min)(caret.offset, static_cast<UINT32>(m_lines[caret.line].text.size()));
    m_selAnchor = anchor;
    m_selCaret = caret;
    if (m_hwnd && IsWindowVisible(m_hwnd)) render();
}

void OcrResultWindow::selectAll() {
    if (m_lines.empty()) return;
    clearRowSelection();
    m_selAnchor = {0, 0};
    const int lastLine = static_cast<int>(m_lines.size()) - 1;
    m_selCaret = {lastLine, static_cast<UINT32>(m_lines[lastLine].text.size())};
    if (m_hwnd && IsWindowVisible(m_hwnd)) render();
}

void OcrResultWindow::clearSelection() {
    m_selAnchor = {};
    m_selCaret = {};
    m_hasCaret = false;
    m_isSelectingText = false;
    clearRowSelection();
    syncImeState(false);
}

int OcrResultWindow::selectedRowStart() const noexcept {
    if (!hasRowSelection()) return -1;
    const int maxRow = static_cast<int>(m_lines.size()) - 1;
    const int a = std::clamp(m_selectedRowAnchor, 0, maxRow);
    const int b = std::clamp(m_selectedRowEnd, 0, maxRow);
    return (std::min)(a, b);
}

int OcrResultWindow::selectedRowEnd() const noexcept {
    if (!hasRowSelection()) return -1;
    const int maxRow = static_cast<int>(m_lines.size()) - 1;
    const int a = std::clamp(m_selectedRowAnchor, 0, maxRow);
    const int b = std::clamp(m_selectedRowEnd, 0, maxRow);
    return (std::max)(a, b);
}

std::string OcrResultWindow::selectedRowsTextUtf8() const {
    if (!hasRowSelection()) return {};
    const int rStart = selectedRowStart();
    const int rEnd = selectedRowEnd();
    if (rStart < 0 || rEnd < rStart) return {};
    std::wstring joined;
    for (int i = rStart; i <= rEnd; ++i) {
        if (i > rStart) joined += L"\r\n";
        joined += m_lines[static_cast<size_t>(i)].text;
    }
    return tools3000::core::WinUtils::wstringToUtf8(joined);
}

void OcrResultWindow::selectRow(int rowIndex, bool extendRange) {
    if (m_isLoadingState || m_lines.empty()) return;
    const int maxRow = static_cast<int>(m_lines.size()) - 1;
    const int target = std::clamp(rowIndex, 0, maxRow);
    const int prevCaretLine = (m_hasCaret && m_selCaret.isValid()) ? m_selCaret.line : -1;

    // 整行选中态与字符级光标/字符选区互斥
    m_selAnchor = {};
    m_selCaret = {};
    m_hasCaret = false;
    m_isSelectingText = false;

    if (extendRange) {
        if (m_selectedRowAnchor >= 0) {
            m_selectedRowAnchor = std::clamp(m_selectedRowAnchor, 0, maxRow);
            m_selectedRowEnd = target;
        } else if (prevCaretLine >= 0) {
            m_selectedRowAnchor = std::clamp(prevCaretLine, 0, maxRow);
            m_selectedRowEnd = target;
        } else {
            m_selectedRowAnchor = target;
            m_selectedRowEnd = target;
        }
    } else {
        m_selectedRowAnchor = target;
        m_selectedRowEnd = target;
    }

    syncImeState(false);
    scrollTextLineIntoView(target);
    if (m_hwnd && IsWindowVisible(m_hwnd)) {
        render();
    }
}

void OcrResultWindow::moveRowSelection(int delta, bool extendRange) {
    if (!hasRowSelection() || m_lines.empty() || delta == 0) return;
    const int maxRow = static_cast<int>(m_lines.size()) - 1;
    if (extendRange) {
        m_selectedRowAnchor = std::clamp(m_selectedRowAnchor, 0, maxRow);
        m_selectedRowEnd = std::clamp(m_selectedRowEnd + delta, 0, maxRow);
    } else {
        const int baseRow = (delta < 0) ? selectedRowStart() : selectedRowEnd();
        const int target = std::clamp(baseRow + delta, 0, maxRow);
        m_selectedRowAnchor = target;
        m_selectedRowEnd = target;
    }
    scrollTextLineIntoView(m_selectedRowEnd);
    if (m_hwnd && IsWindowVisible(m_hwnd)) {
        render();
    }
}

void OcrResultWindow::clearRowSelection() noexcept {
    m_selectedRowAnchor = -1;
    m_selectedRowEnd = -1;
    m_isSelectingRows = false;
}

bool OcrResultWindow::deleteSelectedRows() {
    if (m_isLoadingState || !hasRowSelection()) return false;
    const int rStart = selectedRowStart();
    const int rEnd = selectedRowEnd();
    if (rStart < 0 || rEnd < rStart) return false;
    const int deletedCount = rEnd - rStart + 1;

    const auto outcome = m_document.deleteRowRange(rStart, rEnd);
    if (!outcome.changed) return false;

    m_copiedLineIndex = -1;
    rebuildTextLayout();

    if (!m_lines.empty() && outcome.firstAffectedRow >= 0) {
        const int nextRow = std::clamp(outcome.firstAffectedRow, 0, static_cast<int>(m_lines.size()) - 1);
        m_selectedRowAnchor = nextRow;
        m_selectedRowEnd = nextRow;
        scrollTextLineIntoView(nextRow);
    } else {
        clearSelection();
    }
    syncImeState(false);

    const bool zh = tools3000::core::isUiLanguageChinese();
    std::wstring notice;
    if (zh) {
        notice = L"已删除 " + std::to_wstring(deletedCount) + L" 行 (Ctrl+Z 撤销)";
    } else if (deletedCount == 1) {
        notice = L"Deleted 1 line (Ctrl+Z)";
    } else {
        notice = L"Deleted " + std::to_wstring(deletedCount) + L" lines (Ctrl+Z)";
    }
    setTransientNotice(std::move(notice), 1600ULL);
    return true;
}

bool OcrResultWindow::deleteCurrentOrSelectedLines() {
    if (m_isLoadingState || m_lines.empty()) return false;
    if (hasRowSelection()) {
        return deleteSelectedRows();
    }
    if (!m_hasCaret && !hasSelection()) return false;

    const int maxLine = static_cast<int>(m_lines.size()) - 1;
    int startRow = 0;
    int endRow = 0;
    UINT32 prevCol = 0;
    if (hasSelection()) {
        const TextPosition s = (m_selAnchor < m_selCaret) ? m_selAnchor : m_selCaret;
        const TextPosition e = (m_selAnchor < m_selCaret) ? m_selCaret : m_selAnchor;
        startRow = std::clamp(s.line, 0, maxLine);
        endRow = std::clamp(e.line, 0, maxLine);
        // 跨行选区恰好停在末行第 0 列时不误删未选到字符的下一行
        if (endRow > startRow && e.offset == 0) {
            --endRow;
        }
        prevCol = s.offset;
    } else {
        if (!m_selCaret.isValid()) return false;
        startRow = std::clamp(m_selCaret.line, 0, maxLine);
        endRow = startRow;
        prevCol = m_selCaret.offset;
    }

    const int deletedCount = endRow - startRow + 1;
    const auto outcome = m_document.deleteRowRange(startRow, endRow);
    if (!outcome.changed) return false;

    m_copiedLineIndex = -1;
    clearRowSelection();
    rebuildTextLayout();

    if (!m_lines.empty() && outcome.firstAffectedRow >= 0) {
        const int nextRow = std::clamp(outcome.firstAffectedRow, 0, static_cast<int>(m_lines.size()) - 1);
        const UINT32 nextOff = (std::min)(prevCol, static_cast<UINT32>(m_lines[static_cast<size_t>(nextRow)].text.size()));
        m_selAnchor = {nextRow, nextOff};
        m_selCaret = {nextRow, nextOff};
        m_hasCaret = true;
        scrollTextLineIntoView(nextRow);
    } else {
        clearSelection();
    }
    syncImeState(false);

    const bool zh = tools3000::core::isUiLanguageChinese();
    std::wstring notice;
    if (zh) {
        notice = L"已删除 " + std::to_wstring(deletedCount) + L" 行 (Ctrl+Z 撤销)";
    } else if (deletedCount == 1) {
        notice = L"Deleted 1 line (Ctrl+Z)";
    } else {
        notice = L"Deleted " + std::to_wstring(deletedCount) + L" lines (Ctrl+Z)";
    }
    setTransientNotice(std::move(notice), 1600ULL);
    return true;
}

std::string OcrResultWindow::effectiveCopyTextUtf8() const {
    const OcrViewMode effMode = effectiveViewMode();
    const bool hasCanvasSel = !isShowingTranslated() &&
                              (hasCanvasCharSelection() || !m_selectedCanvasLines.empty());
    if (effMode == OcrViewMode::InPlace) {
        if (isShowingTranslated() && !m_translation.translatedText.empty()) {
            return m_translation.translatedText;
        }
        if (hasCanvasSel) {
            return formatActiveMergedModeForSelection(selectedInPlaceTextUtf8());
        }
        return isTextPaneShowingTranslated() ? m_textPaneOriginalDocument.textUtf8() : m_document.textUtf8();
    }
    if (hasSelection()) {
        return selectedTextUtf8();
    }
    if (hasRowSelection()) {
        return selectedRowsTextUtf8();
    }
    if (effMode == OcrViewMode::Split && hasCanvasSel) {
        return formatActiveMergedModeForSelection(selectedInPlaceTextUtf8());
    }
    return m_document.textUtf8();
}

void OcrResultWindow::copySelectionOrAll() {
    const OcrViewMode effMode = effectiveViewMode();
    if (effMode == OcrViewMode::InPlace && isShowingTranslated() && !m_translation.translatedText.empty()) {
        copyTranslatedText();
        return;
    }
    const bool hasCanvasSel = !isShowingTranslated() &&
                              (hasCanvasCharSelection() || !m_selectedCanvasLines.empty());
    const bool copyingSelection =
        (effMode == OcrViewMode::InPlace && hasCanvasSel) ||
        hasSelection() ||
        hasRowSelection() ||
        (effMode == OcrViewMode::Split && hasCanvasSel);
    if (copyingSelection) {
        const std::string selUtf8 = effectiveCopyTextUtf8();
        if (selUtf8.empty()) return;
        m_copySucceeded = tools3000::core::WinUtils::copyToClipboard(selUtf8);
        m_copiedLineIndex = -1;
        m_copiedSelection = true;
        m_copiedWord = false;
        m_copiedTime = GetTickCount64();
        if (m_hwnd) SetTimer(m_hwnd, CopyStateTimerId, CopyStateDurationMs, nullptr);
        render();
        return;
    }
    copyAll();
}

}  // namespace tools3000::ocr
