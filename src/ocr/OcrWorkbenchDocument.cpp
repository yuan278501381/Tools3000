// ─────────────────────────────────────────────────────────────────────────────
// OcrWorkbenchDocument.cpp — OCR 工作台不可变底稿、行级溯源、事务级 Undo/Redo、
//                            智能文本净化与表格同步领域模型实现
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors.
// ─────────────────────────────────────────────────────────────────────────────

#include "ocr/OcrWorkbenchDocument.h"
#include "core/utils/WinUtils.h"

#include <algorithm>
#include <cmath>
#include <cwctype>
#include <regex>
#include <unordered_map>
#include <utility>

namespace tools3000::ocr {
namespace {

bool isSpaceLikeChar(wchar_t ch) noexcept {
    return ch == L' ' || ch == L'\t' || ch == L'\u00A0' || ch == L'\u3000';
}

bool isCjkIdeographOrKana(wchar_t ch) noexcept {
    return (ch >= 0x3400 && ch <= 0x4DBF) ||
           (ch >= 0x4E00 && ch <= 0x9FFF) ||
           (ch >= 0x3040 && ch <= 0x30FF) ||
           (ch >= 0xAC00 && ch <= 0xD7AF) ||
           (ch >= 0xF900 && ch <= 0xFAFF);
}

bool isCjkFullwidthPunct(wchar_t ch) noexcept {
    if ((ch >= 0x3001 && ch <= 0x303F) ||
        (ch >= 0xFF01 && ch <= 0xFF0F) ||
        (ch >= 0xFF1A && ch <= 0xFF20) ||
        (ch >= 0xFF3B && ch <= 0xFF40) ||
        (ch >= 0xFF5B && ch <= 0xFF65)) {
        return true;
    }
    return ch == L'—' || ch == L'–' || ch == L'…' ||
           ch == L'“' || ch == L'”' || ch == L'‘' || ch == L'’' ||
           ch == L'·' || ch == L'•';
}

bool startsWithAsciiPrefix(std::wstring_view s, std::wstring_view prefix) noexcept {
    return s.size() >= prefix.size() && s.substr(0, prefix.size()) == prefix;
}

bool looksLikeIndentedListOrCodeBody(std::wstring_view body) noexcept {
    if (body.empty()) return false;
    const wchar_t c0 = body.front();
    // 缩进列表项: - / * / + / • / · 或 1. / 1) / 1、
    if (c0 == L'•' || c0 == L'·' || c0 == L'●' || c0 == L'○' || c0 == L'▪' || c0 == L'▫') {
        return true;
    }
    if ((c0 == L'-' || c0 == L'*' || c0 == L'+') && body.size() >= 2 && body[1] == L' ') {
        return true;
    }
    if (c0 >= L'0' && c0 <= L'9') {
        size_t i = 0;
        while (i < body.size() && i < 4 && body[i] >= L'0' && body[i] <= L'9') ++i;
        if (i < body.size() && (body[i] == L'.' || body[i] == L')' || body[i] == L'、')) {
            return true;
        }
    }
    // 代码/JSON/结构化配置特征
    if (c0 == L'{' || c0 == L'}' || c0 == L'[' || c0 == L']' || c0 == L'#' || c0 == L'<') {
        return true;
    }
    if (body.find(L";") != std::wstring_view::npos ||
        body.find(L"::") != std::wstring_view::npos ||
        body.find(L"->") != std::wstring_view::npos ||
        body.find(L"=>") != std::wstring_view::npos ||
        body.find(L"//") != std::wstring_view::npos ||
        body.find(L"/*") != std::wstring_view::npos ||
        body.find(L"\":") != std::wstring_view::npos ||
        body.find(L"\" :") != std::wstring_view::npos) {
        return true;
    }
    static constexpr std::wstring_view kCodePrefixes[] = {
        L"if ", L"if(", L"for ", L"for(", L"while ", L"while(", L"switch ", L"switch(",
        L"return ", L"return;", L"const ", L"let ", L"var ", L"fn ", L"func ", L"function ",
        L"def ", L"class ", L"struct ", L"enum ", L"import ", L"from ", L"export ",
        L"pub ", L"public ", L"private ", L"protected ", L"elif ", L"else:", L"else ",
        L"case ", L"default:", L"try ", L"try:", L"catch ", L"except ", L"finally",
    };
    for (const auto p : kCodePrefixes) {
        if (startsWithAsciiPrefix(body, p)) return true;
    }
    return false;
}

std::wstring collapseSegmentSpacesSmart(std::wstring_view seg) {
    // 1. 先压缩连续空白为单空格，并剥离首尾空白
    std::wstring collapsed;
    collapsed.reserve(seg.size());
    bool inSpace = true;
    for (wchar_t ch : seg) {
        if (isSpaceLikeChar(ch)) {
            if (!inSpace) {
                collapsed.push_back(L' ');
                inSpace = true;
            }
        } else {
            collapsed.push_back(ch);
            inSpace = false;
        }
    }
    if (!collapsed.empty() && collapsed.back() == L' ') {
        collapsed.pop_back();
    }
    if (collapsed.size() < 3) {
        return collapsed;
    }

    // 2. 清理 CJK 字符之间、CJK 与中文全角标点之间、中文全角标点之间的 OCR 误插单空格
    std::wstring out;
    out.reserve(collapsed.size());
    for (size_t i = 0; i < collapsed.size(); ++i) {
        if (collapsed[i] == L' ' && !out.empty() && i + 1 < collapsed.size()) {
            const wchar_t prev = out.back();
            const wchar_t next = collapsed[i + 1];
            const bool prevCjk = isCjkIdeographOrKana(prev);
            const bool nextCjk = isCjkIdeographOrKana(next);
            const bool prevPunct = isCjkFullwidthPunct(prev);
            const bool nextPunct = isCjkFullwidthPunct(next);
            if ((prevCjk && nextCjk) ||
                (prevCjk && nextPunct) ||
                (prevPunct && nextCjk) ||
                (prevPunct && nextPunct)) {
                continue;
            }
        }
        out.push_back(collapsed[i]);
    }
    return out;
}

std::vector<std::wstring> splitWideLinesPreserveInternal(std::wstring_view text) {
    std::vector<std::wstring> out;
    if (text.empty()) return out;
    size_t pos = 0;
    while (pos <= text.size()) {
        const size_t nl = text.find(L'\n', pos);
        std::wstring_view seg = (nl == std::wstring_view::npos)
            ? text.substr(pos)
            : text.substr(pos, nl - pos);
        if (!seg.empty() && seg.back() == L'\r') seg.remove_suffix(1);
        out.emplace_back(seg);
        if (nl == std::wstring_view::npos) break;
        pos = nl + 1;
    }
    // 剔除尾随换行符末尾附带的纯空尾项（防 "line1\r\nline2\r\n" 产生第 3 行幽灵空行），但若原文全空则保留空列表
    if (out.size() > 1 && out.back().empty() &&
        !text.empty() && (text.back() == L'\n' || text.back() == L'\r')) {
        out.pop_back();
    }
    return out;
}

std::vector<std::string> splitTabsTrimmed(std::string_view sv) {
    auto trimOne = [](std::string_view s) -> std::string {
        size_t a = 0;
        while (a < s.size() && (s[a] == ' ' || s[a] == '\r' || s[a] == '\n')) ++a;
        size_t b = s.size();
        while (b > a && (s[b - 1] == ' ' || s[b - 1] == '\r' || s[b - 1] == '\n')) --b;
        return std::string(s.substr(a, b - a));
    };
    std::vector<std::string> parts;
    size_t pos = 0;
    while (pos <= sv.size()) {
        const size_t tab = sv.find('\t', pos);
        const std::string_view seg = (tab == std::string_view::npos)
            ? sv.substr(pos)
            : sv.substr(pos, tab - pos);
        parts.push_back(trimOne(seg));
        if (tab == std::string_view::npos) break;
        pos = tab + 1;
    }
    return parts;
}

void buildRowsFromMergedTextAndMap(
    const std::wstring& mergedWide,
    const std::vector<int>& lineToParagraph,
    bool hasOcrMapping,
    std::vector<DocumentRow>& outRows) {
    outRows.clear();
    if (mergedWide.empty()) return;

    // 将合并文本拆为非空段落行，并用 paragraphBreakBefore 表达 \n\n，彻底杜绝幽灵空行
    size_t pos = 0;
    bool pendingBlank = false;
    while (pos <= mergedWide.size()) {
        const size_t nl = mergedWide.find(L'\n', pos);
        std::wstring seg = (nl == std::wstring::npos)
            ? mergedWide.substr(pos)
            : mergedWide.substr(pos, nl - pos);
        if (!seg.empty() && seg.back() == L'\r') seg.pop_back();
        if (seg.empty()) {
            if (!outRows.empty()) pendingBlank = true;
        } else {
            DocumentRow row{};
            row.text = std::move(seg);
            row.paragraphBreakBefore = pendingBlank;
            outRows.push_back(std::move(row));
            pendingBlank = false;
        }
        if (nl == std::wstring::npos) break;
        pos = nl + 1;
    }

    if (hasOcrMapping) {
        for (size_t ocrIdx = 0; ocrIdx < lineToParagraph.size(); ++ocrIdx) {
            const int rowIdx = lineToParagraph[ocrIdx];
            if (rowIdx >= 0 && rowIdx < static_cast<int>(outRows.size())) {
                outRows[static_cast<size_t>(rowIdx)].sourceOcrLineIds.push_back(static_cast<int>(ocrIdx));
            }
        }
    }
}

} // namespace

bool OcrWorkbenchDocument::isBlankLine(std::wstring_view line) noexcept {
    for (wchar_t ch : line) {
        if (ch == L' ' || ch == L'\t' || ch == L'\r' || ch == L'\n' ||
            ch == L'\u00A0' || ch == L'\u3000') {
            continue;
        }
        return false;
    }
    return true;
}

std::wstring OcrWorkbenchDocument::smartCollapseSpacesInLine(std::wstring_view line,
                                                             bool preserveStructuredIndent) {
    if (line.empty()) return {};

    // 1. 剥离行尾空白
    size_t trimmedEnd = line.size();
    while (trimmedEnd > 0 && (isSpaceLikeChar(line[trimmedEnd - 1]) ||
                              line[trimmedEnd - 1] == L'\r' ||
                              line[trimmedEnd - 1] == L'\n')) {
        --trimmedEnd;
    }
    if (trimmedEnd == 0) return {};

    // 2. 分析行首缩进（区分代码/缩进列表 vs 普通正文多余前导空格）
    size_t leadEnd = 0;
    while (leadEnd < trimmedEnd && isSpaceLikeChar(line[leadEnd])) {
        ++leadEnd;
    }
    const std::wstring_view leading = line.substr(0, leadEnd);
    const std::wstring_view body = line.substr(leadEnd, trimmedEnd - leadEnd);

    std::wstring preservedIndent;
    if (leadEnd > 0) {
        const bool startsWithTab = (leading.front() == L'\t');
        const bool multiIndent = (leadEnd >= 2);
        const bool isCodeOrList = looksLikeIndentedListOrCodeBody(body);
        if (startsWithTab || (multiIndent && (isCodeOrList || preserveStructuredIndent))) {
            // 归一化异常全角/NBSP 前导空格为标准空格，保留真实 Tab 与空格缩进深度
            preservedIndent.reserve(leadEnd);
            for (wchar_t ch : leading) {
                preservedIndent.push_back(ch == L'\t' ? L'\t' : L' ');
            }
        }
    }

    // 3. 若主体内部包含表格列分隔符 \t，逐格净化并保留 \t 分列结构
    if (body.find(L'\t') != std::wstring_view::npos) {
        std::wstring result = preservedIndent;
        size_t pos = 0;
        while (pos <= body.size()) {
            const size_t tab = body.find(L'\t', pos);
            const std::wstring_view cell = (tab == std::wstring_view::npos)
                ? body.substr(pos)
                : body.substr(pos, tab - pos);
            if (pos > 0) result.push_back(L'\t');
            result += collapseSegmentSpacesSmart(cell);
            if (tab == std::wstring_view::npos) break;
            pos = tab + 1;
        }
        return result;
    }

    return preservedIndent + collapseSegmentSpacesSmart(body);
}

std::string OcrWorkbenchDocument::cleanOcrText(std::string_view input,
                                               bool stripBlankLines,
                                               bool collapseSpaces) {
    if (!stripBlankLines && !collapseSpaces) {
        return std::string(input);
    }
    const std::wstring wide = tools3000::core::WinUtils::utf8ToWstring(std::string(input));
    const auto rawLines = splitWideLinesPreserveInternal(wide);

    // 统计文档是否包含 >= 2 行 4+ 空格代码缩进结构
    size_t deepIndentedLines = 0;
    for (const auto& ln : rawLines) {
        size_t lead = 0;
        while (lead < ln.size() && (ln[lead] == L' ' || ln[lead] == L'\t')) ++lead;
        if (lead >= 4 && lead < ln.size()) ++deepIndentedLines;
    }
    const bool structuredIndent = (deepIndentedLines >= 2);

    std::wstring out;
    bool first = true;
    for (const auto& ln : rawLines) {
        const bool blank = isBlankLine(ln);
        if (stripBlankLines && blank) continue;
        if (!first) out.push_back(L'\n');
        first = false;
        out += collapseSpaces ? smartCollapseSpacesInLine(ln, structuredIndent) : ln;
    }
    return tools3000::core::WinUtils::wstringToUtf8(out);
}

std::string OcrWorkbenchDocument::regexReplaceOcrText(std::string_view input,
                                                      std::string_view pattern,
                                                      std::string_view replacement,
                                                      bool& outOk) {
    if (pattern.empty()) {
        outOk = false;
        return std::string(input);
    }
    try {
        const std::regex re(std::string(pattern), std::regex::ECMAScript);
        outOk = true;
        return std::regex_replace(std::string(input), re, std::string(replacement));
    } catch (const std::regex_error&) {
        outOk = false;
        return std::string(input);
    }
}

void OcrWorkbenchDocument::clear() {
    m_originalOcrLines.clear();
    m_originalRawText.clear();
    m_originalRawWide.clear();
    m_originalSource = OcrTextSource::Notice;
    m_defaultLineBreakMode = OcrEngine::kLineBreakModePreserve;
    m_layoutAligned = false;
    m_originalExplicitBlankBefore.clear();
    m_originalTable = {};
    m_tableCellProvenance.clear();
    m_baselinePreserveRows.clear();
    m_baselineMergedRows.clear();
    m_rows.clear();
    m_mergeParagraphs = false;
    m_preserveRawExact = false;
    m_undoStack.clear();
    m_redoStack.clear();
    m_cachedUtf8.clear();
    m_cachedWide.clear();
}

void OcrWorkbenchDocument::load(const std::vector<OcrResult>& ocrLines,
                                const std::string& rawText,
                                OcrTextSource source,
                                std::string defaultLineBreakMode,
                                bool initialMergeParagraphs) {
    m_originalOcrLines = ocrLines;
    m_originalRawText = rawText;
    m_originalRawWide = tools3000::core::WinUtils::utf8ToWstring(rawText);
    m_originalSource = source;
    m_defaultLineBreakMode = OcrEngine::normalizeLineBreakMode(defaultLineBreakMode);
    m_layoutAligned = alignRawTextWithOcrLines(
        m_originalRawText, m_originalOcrLines, &m_originalExplicitBlankBefore);

    m_originalTable = OcrTableReconstructor::reconstruct(m_originalOcrLines);
    indexOriginalTableProvenance();

    m_undoStack.clear();
    m_redoStack.clear();
    rebuildRowsFromOriginal(false);
    m_baselinePreserveRows = m_rows;
    rebuildRowsFromOriginal(true);
    m_baselineMergedRows = m_rows;
    rebuildRowsFromOriginal(initialMergeParagraphs);
}

void OcrWorkbenchDocument::setLoadingPlaceholder(const std::string& statusText) {
    m_originalRawText = statusText;
    m_originalRawWide = tools3000::core::WinUtils::utf8ToWstring(statusText);
    m_originalSource = OcrTextSource::Loading;
    m_layoutAligned = false;
    m_rows.clear();
    for (auto& ln : splitWideLinesPreserveInternal(m_originalRawWide)) {
        DocumentRow row{};
        row.text = std::move(ln);
        m_rows.push_back(std::move(row));
    }
    m_mergeParagraphs = false;
    m_preserveRawExact = true;
    m_undoStack.clear();
    m_redoStack.clear();
    syncSerializedCache();
}

void OcrWorkbenchDocument::rebuildRowsFromOriginal(bool merged) {
    m_mergeParagraphs = merged;
    m_rows.clear();

    if (merged) {
        m_preserveRawExact = false;
        const std::string_view effectiveMode =
            (m_defaultLineBreakMode == OcrEngine::kLineBreakModeSingleLine)
                ? std::string_view(OcrEngine::kLineBreakModeSingleLine)
                : std::string_view(OcrEngine::kLineBreakModeSmartMerge);
        std::vector<int> lineMap;
        std::wstring mergedWide;
        if (m_layoutAligned) {
            mergedWide = formatLayoutForLineBreakModeWithMap(
                m_originalOcrLines, effectiveMode, &lineMap, &m_originalExplicitBlankBefore);
        } else {
            mergedWide = OcrEngine::formatTextForLineBreakMode(m_originalRawWide, effectiveMode);
        }
        buildRowsFromMergedTextAndMap(mergedWide, lineMap, m_layoutAligned, m_rows);
    } else {
        m_preserveRawExact = true;
        auto rawLines = splitWideLinesPreserveInternal(m_originalRawWide);
        m_rows.reserve(rawLines.size());
        size_t nextOcrIdx = 0;
        bool pendingBlank = false;
        for (auto& ln : rawLines) {
            if (isBlankLine(ln)) {
                if (!m_rows.empty()) pendingBlank = true;
                continue;
            }
            DocumentRow row{};
            row.text = std::move(ln);
            row.paragraphBreakBefore = pendingBlank;
            pendingBlank = false;
            if (m_layoutAligned) {
                while (nextOcrIdx < m_originalOcrLines.size() &&
                       m_originalOcrLines[nextOcrIdx].text.find_first_not_of(" \t\r") == std::string::npos) {
                    ++nextOcrIdx;
                }
                if (nextOcrIdx < m_originalOcrLines.size()) {
                    row.sourceOcrLineIds.push_back(static_cast<int>(nextOcrIdx));
                    ++nextOcrIdx;
                }
            }
            m_rows.push_back(std::move(row));
        }
    }

    syncSerializedCache();
}

DocumentSnapshot OcrWorkbenchDocument::captureSnapshot() const {
    return DocumentSnapshot{m_rows, m_mergeParagraphs, m_preserveRawExact};
}

void OcrWorkbenchDocument::restoreSnapshot(const DocumentSnapshot& snap) {
    m_rows = snap.rows;
    m_mergeParagraphs = snap.mergeParagraphs;
    m_preserveRawExact = snap.preserveRawExact;
    syncSerializedCache();
}

void OcrWorkbenchDocument::pushUndoSnapshot() {
    DocumentSnapshot snap = captureSnapshot();
    if (!m_undoStack.empty() && m_undoStack.back() == snap) {
        return;
    }
    if (m_undoStack.size() >= kMaxUndoDepth) {
        m_undoStack.erase(m_undoStack.begin());
    }
    m_undoStack.push_back(std::move(snap));
    m_redoStack.clear();
}

void OcrWorkbenchDocument::syncSerializedCache() {
    if (m_preserveRawExact && !m_mergeParagraphs) {
        m_cachedUtf8 = m_originalRawText;
        m_cachedWide = m_originalRawWide;
        return;
    }
    std::wstring joined;
    size_t estSize = 0;
    for (const auto& r : m_rows) estSize += r.text.size() + 2u;
    joined.reserve(estSize);
    for (size_t i = 0; i < m_rows.size(); ++i) {
        if (i > 0) {
            joined += m_rows[i].paragraphBreakBefore ? L"\n\n" : L"\n";
        }
        joined += m_rows[i].text;
    }
    m_cachedWide = std::move(joined);
    m_cachedUtf8 = tools3000::core::WinUtils::wstringToUtf8(m_cachedWide);
}

bool OcrWorkbenchDocument::hasMultiLineStructuredIndentation() const noexcept {
    size_t deepCount = 0;
    for (const auto& r : m_rows) {
        size_t lead = 0;
        while (lead < r.text.size() && (r.text[lead] == L' ' || r.text[lead] == L'\t')) ++lead;
        if (lead >= 4 && lead < r.text.size()) {
            ++deepCount;
            if (deepCount >= 2) return true;
        }
    }
    return false;
}

std::vector<int> OcrWorkbenchDocument::mergeSortedUniqueIds(const std::vector<int>& a,
                                                            const std::vector<int>& b) {
    std::vector<int> out;
    out.reserve(a.size() + b.size());
    size_t i = 0, j = 0;
    while (i < a.size() && j < b.size()) {
        if (a[i] < b[j]) {
            if (out.empty() || out.back() != a[i]) out.push_back(a[i]);
            ++i;
        } else if (b[j] < a[i]) {
            if (out.empty() || out.back() != b[j]) out.push_back(b[j]);
            ++j;
        } else {
            if (out.empty() || out.back() != a[i]) out.push_back(a[i]);
            ++i;
            ++j;
        }
    }
    while (i < a.size()) {
        if (out.empty() || out.back() != a[i]) out.push_back(a[i]);
        ++i;
    }
    while (j < b.size()) {
        if (out.empty() || out.back() != b[j]) out.push_back(b[j]);
        ++j;
    }
    return out;
}

bool OcrWorkbenchDocument::isModifiedFromOriginal() const noexcept {
    if (m_preserveRawExact && !m_mergeParagraphs) return false;
    const auto& baseline = m_mergeParagraphs ? m_baselineMergedRows : m_baselinePreserveRows;
    return m_rows != baseline;
}

bool OcrWorkbenchDocument::canRestoreOriginal() const noexcept {
    if (m_originalRawText.empty() && m_originalOcrLines.empty()) return false;
    return isModifiedFromOriginal();
}

bool OcrWorkbenchDocument::setMergeParagraphs(bool enabled) {
    if (m_mergeParagraphs == enabled) return false;

    const bool edited = isModifiedFromOriginal();
    if (!edited) {
        // 未编辑时直接从不可变底稿无损重算，保留 100% 几何 2D 排版合并精度与原始换行保真
        rebuildRowsFromOriginal(enabled);
        return true;
    }

    pushUndoSnapshot();
    if (enabled) {
        // 已编辑内容切至合并态：基于当前已编辑行合并，并精确合并每段对应的 sourceOcrLineIds 并集
        const std::string_view effectiveMode =
            (m_defaultLineBreakMode == OcrEngine::kLineBreakModeSingleLine)
                ? std::string_view(OcrEngine::kLineBreakModeSingleLine)
                : std::string_view(OcrEngine::kLineBreakModeSmartMerge);
        std::wstring currentJoined;
        std::vector<size_t> physLineToRow;
        for (size_t r = 0; r < m_rows.size(); ++r) {
            if (r > 0) {
                if (m_rows[r].paragraphBreakBefore) {
                    currentJoined += L"\n\n";
                    physLineToRow.push_back(static_cast<size_t>(-1));
                } else {
                    currentJoined.push_back(L'\n');
                }
            }
            currentJoined += m_rows[r].text;
            physLineToRow.push_back(r);
        }
        std::vector<int> lineToPara;
        const std::wstring mergedWide =
            OcrEngine::formatTextForLineBreakMode(currentJoined, effectiveMode, &lineToPara);

        std::vector<DocumentRow> mergedRows;
        buildRowsFromMergedTextAndMap(mergedWide, {}, false, mergedRows);
        for (size_t p = 0; p < lineToPara.size() && p < physLineToRow.size(); ++p) {
            const int targetRow = lineToPara[p];
            const size_t srcRow = physLineToRow[p];
            if (targetRow >= 0 && targetRow < static_cast<int>(mergedRows.size()) &&
                srcRow < m_rows.size()) {
                mergedRows[static_cast<size_t>(targetRow)].sourceOcrLineIds = mergeSortedUniqueIds(
                    mergedRows[static_cast<size_t>(targetRow)].sourceOcrLineIds,
                    m_rows[srcRow].sourceOcrLineIds);
            }
        }
        m_rows = std::move(mergedRows);
        m_mergeParagraphs = true;
        m_preserveRawExact = false;
        syncSerializedCache();
    } else {
        // 已编辑合并态切回保留换行：从不可变底稿还原分行视图（可用 Ctrl+Z 一键回到切换前的已编辑态）
        rebuildRowsFromOriginal(false);
    }
    return true;
}

bool OcrWorkbenchDocument::stripBlankLines() {
    if (m_rows.empty()) return false;
    bool hasChange = false;
    std::vector<DocumentRow> filtered;
    filtered.reserve(m_rows.size());
    for (const auto& row : m_rows) {
        if (isBlankLine(row.text)) {
            hasChange = true;
            continue;
        }
        DocumentRow copy = row;
        if (copy.paragraphBreakBefore) {
            copy.paragraphBreakBefore = false;
            hasChange = true;
        }
        filtered.push_back(std::move(copy));
    }
    if (!hasChange && m_preserveRawExact && !m_mergeParagraphs) {
        // 原文可能带有前导或尾随空行（已被规范化到非空行外），需检测并诚实清除
        for (const auto& rawLn : splitWideLinesPreserveInternal(m_originalRawWide)) {
            if (isBlankLine(rawLn)) {
                hasChange = true;
                break;
            }
        }
    }
    if (!hasChange) {
        return false; // 诚实反馈：无空行，绝不入 Undo 栈
    }
    pushUndoSnapshot();
    m_rows = std::move(filtered);
    m_preserveRawExact = false;
    syncSerializedCache();
    return true;
}

bool OcrWorkbenchDocument::collapseExtraSpaces() {
    if (m_rows.empty()) return false;
    const bool structuredIndent = hasMultiLineStructuredIndentation();
    bool hasChange = false;
    std::vector<DocumentRow> updated = m_rows;
    for (auto& row : updated) {
        std::wstring cleaned = smartCollapseSpacesInLine(row.text, structuredIndent);
        if (cleaned != row.text) {
            row.text = std::move(cleaned);
            hasChange = true;
        }
    }
    if (!hasChange) {
        return false; // 诚实反馈：无多余空格，绝不入 Undo 栈
    }
    pushUndoSnapshot();
    m_rows = std::move(updated);
    m_preserveRawExact = false;
    syncSerializedCache();
    return true;
}

DocumentZhConvertOutcome OcrWorkbenchDocument::convertChineseScript(
    tools3000::core::text::ChineseConvertProfile profile) {
    DocumentZhConvertOutcome outcome{};
    if (m_rows.empty()) return outcome;

    // 先对全文做一次统一方向判定，防止逐行分别判定导致部分转繁、部分转简
    const auto probe = tools3000::core::text::ChineseScriptConverter::convert(
        m_cachedWide, tools3000::core::text::ChineseConvertDirection::Auto, profile);
    if (!probe.changed || probe.text.empty()) {
        return outcome;
    }

    const bool toTrad = (probe.targetScript == tools3000::core::text::ChineseScriptKind::Traditional);
    const auto fixedDir = toTrad
        ? tools3000::core::text::ChineseConvertDirection::ToTraditional
        : tools3000::core::text::ChineseConvertDirection::ToSimplified;

    bool anyRowChanged = false;
    std::vector<DocumentRow> updated = m_rows;
    for (auto& row : updated) {
        if (row.text.empty()) continue;
        const auto conv = tools3000::core::text::ChineseScriptConverter::convert(row.text, fixedDir, profile);
        if (conv.changed && conv.text != row.text) {
            row.text = conv.text;
            anyRowChanged = true;
        }
    }
    if (!anyRowChanged) {
        return outcome;
    }

    pushUndoSnapshot();
    m_rows = std::move(updated);
    m_preserveRawExact = false;
    syncSerializedCache();
    outcome.changed = true;
    outcome.toTraditional = toTrad;
    return outcome;
}

bool OcrWorkbenchDocument::regexReplace(std::string_view pattern,
                                        std::string_view replacement,
                                        bool& outRegexValid) {
    outRegexValid = false;
    if (pattern.empty()) return false;

    std::regex re;
    try {
        re = std::regex(std::string(pattern), std::regex::ECMAScript);
        outRegexValid = true;
    } catch (const std::regex_error&) {
        outRegexValid = false;
        return false;
    }

    const std::string repStr(replacement);
    bool anyChanged = false;
    std::vector<DocumentRow> updated;
    updated.reserve(m_rows.size());

    for (const auto& row : m_rows) {
        const std::string rowUtf8 = tools3000::core::WinUtils::wstringToUtf8(row.text);
        const std::string replacedUtf8 = std::regex_replace(rowUtf8, re, repStr);
        if (replacedUtf8 == rowUtf8) {
            updated.push_back(row);
            continue;
        }
        anyChanged = true;
        const std::wstring replacedWide = tools3000::core::WinUtils::utf8ToWstring(replacedUtf8);
        if (replacedWide.find(L'\n') == std::wstring::npos) {
            DocumentRow nr = row;
            nr.text = replacedWide;
            updated.push_back(std::move(nr));
        } else {
            // 若替换文本包含换行，拆出的所有新行均继承原行 sourceOcrLineIds
            size_t pos = 0;
            bool firstPart = true;
            while (pos <= replacedWide.size()) {
                const size_t nl = replacedWide.find(L'\n', pos);
                std::wstring seg = (nl == std::wstring::npos)
                    ? replacedWide.substr(pos)
                    : replacedWide.substr(pos, nl - pos);
                if (!seg.empty() && seg.back() == L'\r') seg.pop_back();
                DocumentRow nr{};
                nr.text = std::move(seg);
                nr.sourceOcrLineIds = row.sourceOcrLineIds;
                nr.paragraphBreakBefore = firstPart ? row.paragraphBreakBefore : false;
                updated.push_back(std::move(nr));
                firstPart = false;
                if (nl == std::wstring::npos) break;
                pos = nl + 1;
            }
        }
    }

    if (!anyChanged) {
        // 兜底检查跨行正则（如 pattern 显式匹配 \n）
        const std::string fullReplaced = std::regex_replace(m_cachedUtf8, re, repStr);
        if (fullReplaced == m_cachedUtf8) {
            return false;
        }
        pushUndoSnapshot();
        const std::wstring fullWide = tools3000::core::WinUtils::utf8ToWstring(fullReplaced);
        std::vector<int> allIds;
        for (const auto& r : m_rows) {
            allIds = mergeSortedUniqueIds(allIds, r.sourceOcrLineIds);
        }
        m_rows.clear();
        for (auto& ln : splitWideLinesPreserveInternal(fullWide)) {
            DocumentRow nr{};
            nr.text = std::move(ln);
            nr.sourceOcrLineIds = allIds;
            m_rows.push_back(std::move(nr));
        }
        m_preserveRawExact = false;
        syncSerializedCache();
        return true;
    }

    pushUndoSnapshot();
    m_rows = std::move(updated);
    m_preserveRawExact = false;
    syncSerializedCache();
    return true;
}

DocumentEditOutcome OcrWorkbenchDocument::insertText(DocumentTextPos anchor,
                                                     DocumentTextPos caret,
                                                     const std::wstring& text) {
    DocumentEditOutcome outcome{};
    if (text.empty()) return outcome;

    pushUndoSnapshot();
    if (m_rows.empty()) {
        m_rows.push_back(DocumentRow{L"", {}, false});
        anchor = {0, 0};
        caret = {0, 0};
    }
    if (!caret.isValid()) {
        const int lastIdx = static_cast<int>(m_rows.size()) - 1;
        caret = {lastIdx, static_cast<uint32_t>(m_rows[static_cast<size_t>(lastIdx)].text.size())};
        anchor = caret;
    }

    // 1. 若存在选区，先删除选区并取被合并行的 sourceOcrLineIds 并集
    const int maxLine = static_cast<int>(m_rows.size()) - 1;
    DocumentTextPos start = anchor;
    DocumentTextPos end = caret;
    if (!anchor.isValid()) {
        start = caret;
    }
    if (end.line < start.line || (end.line == start.line && end.offset < start.offset)) {
        std::swap(start, end);
    }
    start.line = std::clamp(start.line, 0, maxLine);
    end.line = std::clamp(end.line, 0, maxLine);
    start.offset = (std::min)(start.offset, static_cast<uint32_t>(m_rows[static_cast<size_t>(start.line)].text.size()));
    end.offset = (std::min)(end.offset, static_cast<uint32_t>(m_rows[static_cast<size_t>(end.line)].text.size()));

    if (start.line != end.line || start.offset != end.offset) {
        if (start.line == end.line) {
            m_rows[static_cast<size_t>(start.line)].text.erase(start.offset, end.offset - start.offset);
        } else {
            std::vector<int> mergedIds = m_rows[static_cast<size_t>(start.line)].sourceOcrLineIds;
            for (int r = start.line + 1; r <= end.line; ++r) {
                mergedIds = mergeSortedUniqueIds(mergedIds, m_rows[static_cast<size_t>(r)].sourceOcrLineIds);
            }
            const std::wstring tail = m_rows[static_cast<size_t>(end.line)].text.substr(end.offset);
            m_rows[static_cast<size_t>(start.line)].text =
                m_rows[static_cast<size_t>(start.line)].text.substr(0, start.offset) + tail;
            m_rows[static_cast<size_t>(start.line)].sourceOcrLineIds = std::move(mergedIds);
            m_rows.erase(m_rows.begin() + start.line + 1, m_rows.begin() + end.line + 1);
        }
    }

    // 2. 插入文本（含 Enter / 粘贴多行拆行，新拆出行继承父行 sourceOcrLineIds）
    int curLine = std::clamp(start.line, 0, static_cast<int>(m_rows.size()) - 1);
    uint32_t curOff = (std::min)(start.offset, static_cast<uint32_t>(m_rows[static_cast<size_t>(curLine)].text.size()));
    const int firstRow = curLine;

    size_t segStart = 0;
    while (segStart <= text.size()) {
        const size_t nl = text.find(L'\n', segStart);
        std::wstring seg = (nl == std::wstring::npos)
            ? text.substr(segStart)
            : text.substr(segStart, nl - segStart);
        if (!seg.empty() && seg.back() == L'\r') seg.pop_back();

        if (!seg.empty()) {
            m_rows[static_cast<size_t>(curLine)].text.insert(curOff, seg);
            curOff += static_cast<uint32_t>(seg.size());
        }
        if (nl == std::wstring::npos) break;

        auto& parentRow = m_rows[static_cast<size_t>(curLine)];
        const std::wstring remainder = parentRow.text.substr(curOff);
        parentRow.text.erase(curOff);
        DocumentRow nextRow{};
        nextRow.text = remainder;
        nextRow.sourceOcrLineIds = parentRow.sourceOcrLineIds;
        nextRow.paragraphBreakBefore = false;
        m_rows.insert(m_rows.begin() + curLine + 1, std::move(nextRow));
        ++curLine;
        curOff = 0;
        segStart = nl + 1;
    }

    m_preserveRawExact = false;
    syncSerializedCache();
    outcome.changed = true;
    outcome.newAnchor = {curLine, curOff};
    outcome.newCaret = {curLine, curOff};
    outcome.firstAffectedRow = firstRow;
    outcome.lastAffectedRow = curLine;
    return outcome;
}

DocumentEditOutcome OcrWorkbenchDocument::deleteBackward(DocumentTextPos anchor, DocumentTextPos caret) {
    DocumentEditOutcome outcome{};
    if (m_rows.empty() || !caret.isValid()) return outcome;

    const int maxLine = static_cast<int>(m_rows.size()) - 1;
    const bool hasSel = anchor.isValid() && (anchor.line != caret.line || anchor.offset != caret.offset);
    if (hasSel) {
        DocumentTextPos start = anchor;
        DocumentTextPos end = caret;
        if (end.line < start.line || (end.line == start.line && end.offset < start.offset)) {
            std::swap(start, end);
        }
        start.line = std::clamp(start.line, 0, maxLine);
        end.line = std::clamp(end.line, 0, maxLine);
        start.offset = (std::min)(start.offset, static_cast<uint32_t>(m_rows[static_cast<size_t>(start.line)].text.size()));
        end.offset = (std::min)(end.offset, static_cast<uint32_t>(m_rows[static_cast<size_t>(end.line)].text.size()));

        pushUndoSnapshot();
        if (start.line == end.line) {
            m_rows[static_cast<size_t>(start.line)].text.erase(start.offset, end.offset - start.offset);
        } else {
            std::vector<int> mergedIds = m_rows[static_cast<size_t>(start.line)].sourceOcrLineIds;
            for (int r = start.line + 1; r <= end.line; ++r) {
                mergedIds = mergeSortedUniqueIds(mergedIds, m_rows[static_cast<size_t>(r)].sourceOcrLineIds);
            }
            const std::wstring tail = m_rows[static_cast<size_t>(end.line)].text.substr(end.offset);
            m_rows[static_cast<size_t>(start.line)].text =
                m_rows[static_cast<size_t>(start.line)].text.substr(0, start.offset) + tail;
            m_rows[static_cast<size_t>(start.line)].sourceOcrLineIds = std::move(mergedIds);
            m_rows.erase(m_rows.begin() + start.line + 1, m_rows.begin() + end.line + 1);
        }
        m_preserveRawExact = false;
        syncSerializedCache();
        outcome.changed = true;
        outcome.newAnchor = start;
        outcome.newCaret = start;
        outcome.firstAffectedRow = start.line;
        outcome.lastAffectedRow = start.line;
        return outcome;
    }

    int curLine = std::clamp(caret.line, 0, maxLine);
    uint32_t curOff = (std::min)(caret.offset, static_cast<uint32_t>(m_rows[static_cast<size_t>(curLine)].text.size()));
    if (curOff > 0) {
        pushUndoSnapshot();
        auto& lineText = m_rows[static_cast<size_t>(curLine)].text;
        uint32_t eraseCount = 1;
        if (curOff >= 2) {
            const wchar_t low = lineText[curOff - 1];
            const wchar_t high = lineText[curOff - 2];
            if (low >= 0xDC00 && low <= 0xDFFF && high >= 0xD800 && high <= 0xDBFF) {
                eraseCount = 2;
            }
        }
        lineText.erase(curOff - eraseCount, eraseCount);
        curOff -= eraseCount;
    } else if (curLine > 0) {
        pushUndoSnapshot();
        auto& prevRow = m_rows[static_cast<size_t>(curLine - 1)];
        const auto& curRow = m_rows[static_cast<size_t>(curLine)];
        const uint32_t prevLen = static_cast<uint32_t>(prevRow.text.size());
        prevRow.text += curRow.text;
        prevRow.sourceOcrLineIds = mergeSortedUniqueIds(prevRow.sourceOcrLineIds, curRow.sourceOcrLineIds);
        m_rows.erase(m_rows.begin() + curLine);
        --curLine;
        curOff = prevLen;
    } else {
        return outcome;
    }

    m_preserveRawExact = false;
    syncSerializedCache();
    outcome.changed = true;
    outcome.newAnchor = {curLine, curOff};
    outcome.newCaret = {curLine, curOff};
    outcome.firstAffectedRow = curLine;
    outcome.lastAffectedRow = curLine;
    return outcome;
}

DocumentEditOutcome OcrWorkbenchDocument::deleteForward(DocumentTextPos anchor, DocumentTextPos caret) {
    DocumentEditOutcome outcome{};
    if (m_rows.empty() || !caret.isValid()) return outcome;

    const bool hasSel = anchor.isValid() && (anchor.line != caret.line || anchor.offset != caret.offset);
    if (hasSel) {
        return deleteBackward(anchor, caret);
    }

    const int maxLine = static_cast<int>(m_rows.size()) - 1;
    int curLine = std::clamp(caret.line, 0, maxLine);
    uint32_t curOff = (std::min)(caret.offset, static_cast<uint32_t>(m_rows[static_cast<size_t>(curLine)].text.size()));
    if (curOff < m_rows[static_cast<size_t>(curLine)].text.size()) {
        pushUndoSnapshot();
        auto& lineText = m_rows[static_cast<size_t>(curLine)].text;
        uint32_t eraseCount = 1;
        if (curOff + 1 < lineText.size()) {
            const wchar_t high = lineText[curOff];
            const wchar_t low = lineText[curOff + 1];
            if (high >= 0xD800 && high <= 0xDBFF && low >= 0xDC00 && low <= 0xDFFF) {
                eraseCount = 2;
            }
        }
        lineText.erase(curOff, eraseCount);
    } else if (curLine + 1 < static_cast<int>(m_rows.size())) {
        pushUndoSnapshot();
        auto& curRow = m_rows[static_cast<size_t>(curLine)];
        const auto& nextRow = m_rows[static_cast<size_t>(curLine + 1)];
        curRow.text += nextRow.text;
        curRow.sourceOcrLineIds = mergeSortedUniqueIds(curRow.sourceOcrLineIds, nextRow.sourceOcrLineIds);
        m_rows.erase(m_rows.begin() + curLine + 1);
    } else {
        return outcome;
    }

    m_preserveRawExact = false;
    syncSerializedCache();
    outcome.changed = true;
    outcome.newAnchor = {curLine, curOff};
    outcome.newCaret = {curLine, curOff};
    outcome.firstAffectedRow = curLine;
    outcome.lastAffectedRow = curLine;
    return outcome;
}

DocumentEditOutcome OcrWorkbenchDocument::deleteRowRange(int startRow, int endRow) {
    DocumentEditOutcome outcome{};
    if (m_rows.empty()) return outcome;

    if (startRow > endRow) {
        std::swap(startRow, endRow);
    }
    const int rowCountInt = static_cast<int>(m_rows.size());
    if (endRow < 0 || startRow >= rowCountInt) {
        return outcome;
    }

    startRow = (std::max)(0, startRow);
    endRow = (std::min)(rowCountInt - 1, endRow);

    pushUndoSnapshot();

    const bool deletedStartHadBreak = m_rows[static_cast<size_t>(startRow)].paragraphBreakBefore;
    m_rows.erase(m_rows.begin() + startRow, m_rows.begin() + endRow + 1);

    if (!m_rows.empty()) {
        if (startRow == 0) {
            // 新首行前不存在上一段，必须清零段落空隙标志防止幽灵段距
            m_rows.front().paragraphBreakBefore = false;
        } else if (startRow < static_cast<int>(m_rows.size()) && deletedStartHadBreak) {
            // 保留被删除段落首行原本携带的段间空隙语义至顺延顶上的下一行
            m_rows[static_cast<size_t>(startRow)].paragraphBreakBefore = true;
        }
    }

    m_preserveRawExact = false;
    syncSerializedCache();

    outcome.changed = true;
    if (!m_rows.empty()) {
        const int nextRow = (std::min)(startRow, static_cast<int>(m_rows.size()) - 1);
        outcome.firstAffectedRow = nextRow;
        outcome.lastAffectedRow = nextRow;
        outcome.newAnchor = {nextRow, 0u};
        outcome.newCaret = {nextRow, 0u};
    } else {
        outcome.firstAffectedRow = -1;
        outcome.lastAffectedRow = -1;
        outcome.newAnchor = {};
        outcome.newCaret = {};
    }
    return outcome;
}

DocumentEditOutcome OcrWorkbenchDocument::applyRoiReRecognize(
    const cv::Rect& imageRoi,
    const std::vector<OcrResult>& roiLines,
    const std::string& roiText) {
    DocumentEditOutcome outcome{};
    std::string finalText = roiText;
    if (finalText.empty()) {
        for (const auto& l : roiLines) {
            if (l.text.empty()) continue;
            if (!finalText.empty()) finalText += "\r\n";
            finalText += l.text;
        }
    }
    if (finalText.empty()) return outcome;

    const std::wstring rawW = tools3000::core::WinUtils::utf8ToWstring(finalText);
    std::wstring formattedW = rawW;
    if (m_mergeParagraphs) {
        const std::string_view effectiveMode =
            (m_defaultLineBreakMode == OcrEngine::kLineBreakModeSingleLine)
                ? std::string_view(OcrEngine::kLineBreakModeSingleLine)
                : std::string_view(OcrEngine::kLineBreakModeSmartMerge);
        formattedW = OcrEngine::formatTextForLineBreakMode(rawW, effectiveMode);
    }
    auto newWideLines = splitWideLinesPreserveInternal(formattedW);
    if (newWideLines.empty()) return outcome;

    // 1. 查找与 ROI 重叠的原图 OCR 行集合
    std::vector<int> overlappingOcrIds;
    const float roiCy = static_cast<float>(imageRoi.y) + static_cast<float>(imageRoi.height) * 0.5f;
    for (int i = 0; i < static_cast<int>(m_originalOcrLines.size()); ++i) {
        const cv::Rect& b = m_originalOcrLines[static_cast<size_t>(i)].box;
        if (b.width <= 0 || b.height <= 0) continue;
        const cv::Rect inter = b & imageRoi;
        if (inter.area() <= 0) continue;
        const float boxArea = static_cast<float>((std::max)(1, b.area()));
        const float areaOverlap = static_cast<float>(inter.area()) / boxArea;
        const float bCy = static_cast<float>(b.y) + static_cast<float>(b.height) * 0.5f;
        const bool centerInRoiY = (bCy >= static_cast<float>(imageRoi.y) &&
                                   bCy <= static_cast<float>(imageRoi.y + imageRoi.height));
        const float horizRatio = static_cast<float>(inter.width) / static_cast<float>((std::max)(1, b.width));
        if (areaOverlap >= 0.35f || (centerInRoiY && horizRatio >= 0.35f)) {
            overlappingOcrIds.push_back(i);
        }
    }

    pushUndoSnapshot();

    // 2. 若存在重叠的现有 DocumentRow，原位替换该连续区间并保持 sourceOcrLineIds 溯源
    int firstHitRow = -1;
    int lastHitRow = -1;
    if (!overlappingOcrIds.empty()) {
        for (int ocrId : overlappingOcrIds) {
            const auto matchedRows = textRowsForOcrLine(ocrId);
            for (int r : matchedRows) {
                if (firstHitRow < 0 || r < firstHitRow) firstHitRow = r;
                if (r > lastHitRow) lastHitRow = r;
            }
        }
    }

    std::vector<DocumentRow> replacementRows;
    replacementRows.reserve(newWideLines.size());
    for (size_t i = 0; i < newWideLines.size(); ++i) {
        DocumentRow row{};
        row.text = std::move(newWideLines[i]);
        if (!overlappingOcrIds.empty()) {
            if (newWideLines.size() == overlappingOcrIds.size()) {
                row.sourceOcrLineIds = {overlappingOcrIds[i]};
            } else {
                row.sourceOcrLineIds = overlappingOcrIds;
            }
        }
        replacementRows.push_back(std::move(row));
    }

    int insertAt = static_cast<int>(m_rows.size());
    if (firstHitRow >= 0 && lastHitRow >= firstHitRow && lastHitRow < static_cast<int>(m_rows.size())) {
        const bool keepBreakBefore = m_rows[static_cast<size_t>(firstHitRow)].paragraphBreakBefore;
        replacementRows.front().paragraphBreakBefore = keepBreakBefore;
        m_rows.erase(m_rows.begin() + firstHitRow, m_rows.begin() + lastHitRow + 1);
        m_rows.insert(m_rows.begin() + firstHitRow, replacementRows.begin(), replacementRows.end());
        insertAt = firstHitRow;
        outcome.replacedInPlace = true;
    } else {
        // 3. 无重叠行时，按原图纵向中心坐标找到有序插入点（绝不无脑追加至末尾）
        for (int r = 0; r < static_cast<int>(m_rows.size()); ++r) {
            float rowTopCy = -1.0f;
            for (int oid : m_rows[static_cast<size_t>(r)].sourceOcrLineIds) {
                if (oid >= 0 && oid < static_cast<int>(m_originalOcrLines.size())) {
                    const auto& b = m_originalOcrLines[static_cast<size_t>(oid)].box;
                    if (b.height > 0) {
                        const float cy = static_cast<float>(b.y) + static_cast<float>(b.height) * 0.5f;
                        if (rowTopCy < 0.0f || cy < rowTopCy) rowTopCy = cy;
                    }
                }
            }
            if (rowTopCy >= 0.0f && rowTopCy > roiCy) {
                insertAt = r;
                break;
            }
        }
        m_rows.insert(m_rows.begin() + insertAt, replacementRows.begin(), replacementRows.end());
        outcome.replacedInPlace = false;
    }

    m_preserveRawExact = false;
    syncSerializedCache();

    const int endRow = insertAt + static_cast<int>(replacementRows.size()) - 1;
    outcome.changed = true;
    outcome.firstAffectedRow = insertAt;
    outcome.lastAffectedRow = endRow;
    outcome.newAnchor = {insertAt, 0u};
    outcome.newCaret = {endRow, static_cast<uint32_t>(m_rows[static_cast<size_t>(endRow)].text.size())};
    return outcome;
}

bool OcrWorkbenchDocument::replaceWithAiText(const std::string& markdownText) {
    if (markdownText.empty()) return false;
    pushUndoSnapshot();
    const std::wstring w = tools3000::core::WinUtils::utf8ToWstring(markdownText);
    const std::wstring formatted = m_mergeParagraphs
        ? OcrEngine::formatTextForLineBreakMode(
              w,
              m_defaultLineBreakMode == OcrEngine::kLineBreakModeSingleLine
                  ? std::string_view(OcrEngine::kLineBreakModeSingleLine)
                  : std::string_view(OcrEngine::kLineBreakModeSmartMerge))
        : w;
    m_rows.clear();
    if (m_mergeParagraphs) {
        buildRowsFromMergedTextAndMap(formatted, {}, false, m_rows);
    } else {
        for (auto& ln : splitWideLinesPreserveInternal(formatted)) {
            DocumentRow row{};
            row.text = std::move(ln);
            m_rows.push_back(std::move(row));
        }
    }
    m_preserveRawExact = false;
    syncSerializedCache();
    return true;
}

bool OcrWorkbenchDocument::undo() {
    if (m_undoStack.empty()) return false;
    m_redoStack.push_back(captureSnapshot());
    DocumentSnapshot prev = std::move(m_undoStack.back());
    m_undoStack.pop_back();
    restoreSnapshot(prev);
    return true;
}

bool OcrWorkbenchDocument::redo() {
    if (m_redoStack.empty()) return false;
    m_undoStack.push_back(captureSnapshot());
    DocumentSnapshot next = std::move(m_redoStack.back());
    m_redoStack.pop_back();
    restoreSnapshot(next);
    return true;
}

bool OcrWorkbenchDocument::restoreOriginal() {
    if (!canRestoreOriginal()) return false;
    pushUndoSnapshot();
    rebuildRowsFromOriginal(m_mergeParagraphs);
    return true;
}

int OcrWorkbenchDocument::primaryTextRowForOcrLine(int ocrLineId) const noexcept {
    if (ocrLineId < 0 || ocrLineId >= static_cast<int>(m_originalOcrLines.size())) {
        return -1;
    }
    for (int r = 0; r < static_cast<int>(m_rows.size()); ++r) {
        const auto& ids = m_rows[static_cast<size_t>(r)].sourceOcrLineIds;
        if (std::binary_search(ids.begin(), ids.end(), ocrLineId)) {
            return r;
        }
    }
    return -1;
}

std::vector<int> OcrWorkbenchDocument::textRowsForOcrLine(int ocrLineId) const {
    std::vector<int> out;
    if (ocrLineId < 0 || ocrLineId >= static_cast<int>(m_originalOcrLines.size())) {
        return out;
    }
    for (int r = 0; r < static_cast<int>(m_rows.size()); ++r) {
        const auto& ids = m_rows[static_cast<size_t>(r)].sourceOcrLineIds;
        if (std::binary_search(ids.begin(), ids.end(), ocrLineId)) {
            out.push_back(r);
        }
    }
    return out;
}

std::vector<int> OcrWorkbenchDocument::ocrLinesForTextRow(int textRow) const {
    if (textRow < 0 || textRow >= static_cast<int>(m_rows.size())) {
        return {};
    }
    return m_rows[static_cast<size_t>(textRow)].sourceOcrLineIds;
}

void OcrWorkbenchDocument::indexOriginalTableProvenance() {
    m_tableCellProvenance.clear();
    if (!m_originalTable.isTable || m_originalTable.cells.empty()) return;

    struct SourceSeg {
        int ocrLineId = -1;
        int tabSubIndex = 0;
        std::string text;
        bool claimed = false;
    };
    std::vector<SourceSeg> segs;
    segs.reserve(m_originalOcrLines.size() * 2u);
    for (int i = 0; i < static_cast<int>(m_originalOcrLines.size()); ++i) {
        const auto parts = splitTabsTrimmed(m_originalOcrLines[static_cast<size_t>(i)].text);
        for (int p = 0; p < static_cast<int>(parts.size()); ++p) {
            if (!parts[static_cast<size_t>(p)].empty()) {
                segs.push_back(SourceSeg{i, p, parts[static_cast<size_t>(p)], false});
            }
        }
    }

    m_tableCellProvenance.resize(m_originalTable.rowCount);
    for (size_t r = 0; r < m_originalTable.rowCount; ++r) {
        m_tableCellProvenance[r].resize(m_originalTable.colCount);
        for (size_t c = 0; c < m_originalTable.colCount; ++c) {
            const std::string& cellText = m_originalTable.cells[r][c];
            if (cellText.empty()) continue;
            // 优先精确匹配，其次子串包含匹配（兼容 OcrTableReconstructor 剥离尾随孤立标点）
            int matchedIdx = -1;
            for (size_t s = 0; s < segs.size(); ++s) {
                if (!segs[s].claimed && segs[s].text == cellText) {
                    matchedIdx = static_cast<int>(s);
                    break;
                }
            }
            if (matchedIdx < 0) {
                for (size_t s = 0; s < segs.size(); ++s) {
                    if (!segs[s].claimed &&
                        (segs[s].text.find(cellText) != std::string::npos ||
                         cellText.find(segs[s].text) != std::string::npos)) {
                        matchedIdx = static_cast<int>(s);
                        break;
                    }
                }
            }
            if (matchedIdx >= 0) {
                segs[static_cast<size_t>(matchedIdx)].claimed = true;
                m_tableCellProvenance[r][c] = CellProvenance{
                    segs[static_cast<size_t>(matchedIdx)].ocrLineId,
                    segs[static_cast<size_t>(matchedIdx)].tabSubIndex
                };
            }
        }
    }
}

OcrTableGrid OcrWorkbenchDocument::buildEffectiveTable() const {
    if (!m_originalTable.isTable) return {};
    if (!isModifiedFromOriginal()) {
        return m_originalTable; // 无编辑时 0 额外开销直接复用原始重建表格
    }

    // 为每个原始 ocrLineId 解析其在当前编辑态下的最新文本
    std::unordered_map<int, std::vector<int>> ocrToRows;
    for (int r = 0; r < static_cast<int>(m_rows.size()); ++r) {
        for (int oid : m_rows[static_cast<size_t>(r)].sourceOcrLineIds) {
            ocrToRows[oid].push_back(r);
        }
    }

    auto resolveUpdatedOcrLineUtf8 = [&](int ocrId, bool& outPresent) -> std::string {
        const auto it = ocrToRows.find(ocrId);
        if (it == ocrToRows.end() || it->second.empty()) {
            outPresent = false;
            return {};
        }
        outPresent = true;
        const auto& rowIndices = it->second;
        if (rowIndices.size() == 1u) {
            const auto& docRow = m_rows[static_cast<size_t>(rowIndices[0])];
            if (docRow.sourceOcrLineIds.size() == 1u) {
                return tools3000::core::WinUtils::wstringToUtf8(docRow.text);
            }
            // 多个 ocrLineId 合并进同一 DocumentRow（如合并段落态或手动并行）
            const std::string joined = tools3000::core::WinUtils::wstringToUtf8(docRow.text);
            const auto parts = splitTabsTrimmed(joined);
            for (size_t k = 0; k < docRow.sourceOcrLineIds.size(); ++k) {
                if (docRow.sourceOcrLineIds[k] == ocrId && k < parts.size()) {
                    return parts[k];
                }
            }
            return joined;
        }
        // 单个 ocrLineId 被拆为多行：合并回单元格文本
        std::wstring combined;
        for (int rIdx : rowIndices) {
            if (!combined.empty() && !m_rows[static_cast<size_t>(rIdx)].text.empty()) {
                combined.push_back(L' ');
            }
            combined += m_rows[static_cast<size_t>(rIdx)].text;
        }
        return tools3000::core::WinUtils::wstringToUtf8(combined);
    };

    OcrTableGrid synced{};
    synced.isTable = true;
    synced.colCount = m_originalTable.colCount;
    synced.cells.reserve(m_originalTable.rowCount);

    for (size_t r = 0; r < m_originalTable.rowCount; ++r) {
        std::vector<std::string> rowCells = m_originalTable.cells[r];
        bool rowHadAnyTrackedCell = false;
        bool rowHasAnySurvivingCell = false;

        for (size_t c = 0; c < m_originalTable.colCount; ++c) {
            if (r >= m_tableCellProvenance.size() || c >= m_tableCellProvenance[r].size()) {
                continue;
            }
            const CellProvenance prov = m_tableCellProvenance[r][c];
            if (prov.ocrLineId < 0 || prov.ocrLineId >= static_cast<int>(m_originalOcrLines.size())) {
                continue;
            }
            rowHadAnyTrackedCell = true;
            bool present = false;
            const std::string latestLine = resolveUpdatedOcrLineUtf8(prov.ocrLineId, present);
            if (!present) {
                rowCells[c].clear();
                continue;
            }
            rowHasAnySurvivingCell = true;
            const auto origParts = splitTabsTrimmed(m_originalOcrLines[static_cast<size_t>(prov.ocrLineId)].text);
            if (origParts.size() <= 1u) {
                const auto latestParts = splitTabsTrimmed(latestLine);
                rowCells[c] = latestParts.empty() ? std::string{} : latestParts.front();
            } else {
                const auto latestParts = splitTabsTrimmed(latestLine);
                if (prov.tabSubIndex >= 0 && static_cast<size_t>(prov.tabSubIndex) < latestParts.size()) {
                    rowCells[c] = latestParts[static_cast<size_t>(prov.tabSubIndex)];
                } else if (latestParts.size() == 1u && prov.tabSubIndex == 0) {
                    rowCells[c] = latestParts.front();
                }
            }
        }

        if (rowHadAnyTrackedCell && !rowHasAnySurvivingCell) {
            continue; // 该表格行所有单元格来源行均已被用户删除
        }
        synced.cells.push_back(std::move(rowCells));
    }

    synced.rowCount = synced.cells.size();
    if (synced.rowCount < OcrTableConstants::kMinTableRows || synced.colCount < OcrTableConstants::kMinTableCols) {
        return m_originalTable;
    }
    return synced;
}

} // namespace tools3000::ocr
