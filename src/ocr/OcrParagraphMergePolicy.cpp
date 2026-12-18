// ─────────────────────────────────────────────────────────────────────────────
// OcrParagraphMergePolicy.cpp — OCR 文本来源隔离与 2D 几何/文本双轨段落合并实现
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors.
// ─────────────────────────────────────────────────────────────────────────────

#include "ocr/OcrParagraphMergePolicy.h"
#include "ocr/OcrEngine.h"
#include "core/utils/WinUtils.h"

#include <algorithm>
#include <cmath>
#include <unordered_map>

namespace tools3000::ocr {

namespace {

bool isCjkOrFullwidthChar(wchar_t ch) noexcept {
    return (ch >= 0x3400 && ch <= 0x4DBF) ||
           (ch >= 0x4E00 && ch <= 0x9FFF) ||
           (ch >= 0x2E80 && ch <= 0x2FDF) ||
           (ch >= 0x3000 && ch <= 0x33FF) ||
           (ch >= 0xAC00 && ch <= 0xD7AF) ||
           (ch >= 0xF900 && ch <= 0xFAFF) ||
           (ch >= 0xFE10 && ch <= 0xFE6F) ||
           (ch >= 0xFF00 && ch <= 0xFFEF) ||
           (ch >= 0xD840 && ch <= 0xD884) ||
           (ch >= 0xDC00 && ch <= 0xDFFF);
}

bool isAsciiAlphaChar(wchar_t ch) noexcept {
    return (ch >= L'a' && ch <= L'z') || (ch >= L'A' && ch <= L'Z');
}

bool isAsciiDigitChar(wchar_t ch) noexcept {
    return ch >= L'0' && ch <= L'9';
}

bool isSentenceTerminalPunctChar(wchar_t ch) noexcept {
    return ch == L'。' || ch == L'！' || ch == L'？' || ch == L'；' || ch == L'：' ||
           ch == L'.'  || ch == L'!'  || ch == L'?'  || ch == L';'  || ch == L':';
}

bool looksLikeListOrHeadingText(std::wstring_view trimmed) noexcept {
    if (trimmed.empty()) return false;
    const wchar_t c0 = trimmed.front();
    if (c0 == L'#' || c0 == L'•' || c0 == L'·' || c0 == L'●' || c0 == L'○' ||
        c0 == L'▪' || c0 == L'▫' || c0 == L'—') {
        return true;
    }
    if ((c0 == L'-' || c0 == L'*' || c0 == L'+') && trimmed.size() >= 2 && trimmed[1] == L' ') {
        return true;
    }
    size_t idx = 0;
    if (c0 == L'(' || c0 == L'（' || c0 == L'[') {
        ++idx;
    }
    size_t digits = 0;
    while (idx < trimmed.size() && isAsciiDigitChar(trimmed[idx]) && digits < 4) {
        ++idx;
        ++digits;
    }
    if (digits > 0 && idx < trimmed.size()) {
        const wchar_t sep = trimmed[idx];
        if (sep == L'.' || sep == L')' || sep == L'）' || sep == L']' || sep == L'、') {
            if (idx + 1 >= trimmed.size() || trimmed[idx + 1] == L' ' || isCjkOrFullwidthChar(trimmed[idx + 1])) {
                return true;
            }
        }
    }
    return false;
}

std::wstring_view trimOcrLineView(std::wstring_view s) noexcept {
    size_t a = 0;
    while (a < s.size() && (s[a] == L' ' || s[a] == L'\t' || s[a] == L'\r')) ++a;
    size_t b = s.size();
    while (b > a && (s[b - 1] == L' ' || s[b - 1] == L'\t' || s[b - 1] == L'\r')) --b;
    return s.substr(a, b - a);
}

void appendSmartJoinedSegment(std::wstring& out, std::wstring_view cur) {
    const wchar_t prevLast = out.back();
    const wchar_t curFirst = cur.front();
    if (prevLast == L'-' && out.size() >= 2 && isAsciiAlphaChar(out[out.size() - 2]) &&
        (curFirst >= L'a' && curFirst <= L'z')) {
        out.pop_back();
    } else if (!isCjkOrFullwidthChar(prevLast) && !isCjkOrFullwidthChar(curFirst)) {
        out += L' ';
    }
    out.append(cur.data(), cur.size());
}

float percentileValue(std::vector<float> values, float ratio) noexcept {
    if (values.empty()) return 0.0f;
    std::sort(values.begin(), values.end());
    const float clamped = std::clamp(ratio, 0.0f, 1.0f);
    const size_t idx = static_cast<size_t>(std::floor(clamped * static_cast<float>(values.size() - 1)));
    return values[idx];
}

struct RegionGeometryStats {
    size_t validCount = 0;
    size_t bodyCount = 0;
    float medianH = 20.0f;
    float colLeft = 0.0f;
    float colRight = 0.0f;
    float colWidth = 1.0f;
    float medianGap = 4.0f;
};

std::unordered_map<int, RegionGeometryStats> analyzeRegionGeometries(
    const std::vector<OcrResult>& lines,
    const std::vector<std::wstring>& wideLines) {
    struct RegionBucket {
        std::vector<size_t> indices;
        std::vector<float> heights;
    };
    std::unordered_map<int, RegionBucket> buckets;
    for (size_t i = 0; i < lines.size(); ++i) {
        if (trimOcrLineView(wideLines[i]).empty()) continue;
        const auto& box = lines[i].box;
        if (box.width <= 0 || box.height <= 0) continue;
        auto& b = buckets[lines[i].layoutRegionId];
        b.indices.push_back(i);
        b.heights.push_back(static_cast<float>(box.height));
    }

    std::unordered_map<int, RegionGeometryStats> statsMap;
    for (auto& [regionId, bucket] : buckets) {
        RegionGeometryStats st{};
        st.validCount = bucket.indices.size();
        st.medianH = (std::max)(8.0f, percentileValue(bucket.heights, 0.50f));

        std::vector<float> bodyLefts;
        std::vector<float> bodyRights;
        std::vector<float> gaps;
        const cv::Rect* prevBodyBox = nullptr;
        for (size_t idx : bucket.indices) {
            const auto& box = lines[idx].box;
            const bool isBodyHeight = static_cast<float>(box.height) <= st.medianH * 1.25f;
            if (isBodyHeight) {
                bodyLefts.push_back(static_cast<float>(box.x));
                bodyRights.push_back(static_cast<float>(box.x + box.width));
            }
            if (prevBodyBox != nullptr) {
                const float dy = static_cast<float>(box.y - (prevBodyBox->y + prevBodyBox->height));
                if (dy >= -st.medianH * 0.25f && dy <= st.medianH * 2.5f) {
                    gaps.push_back((std::max)(0.0f, dy));
                }
            }
            prevBodyBox = &box;
        }
        if (bodyLefts.empty()) {
            for (size_t idx : bucket.indices) {
                const auto& box = lines[idx].box;
                bodyLefts.push_back(static_cast<float>(box.x));
                bodyRights.push_back(static_cast<float>(box.x + box.width));
            }
        }
        st.bodyCount = bodyLefts.size();
        st.colLeft = percentileValue(bodyLefts, 0.20f);
        st.colRight = (bodyRights.size() <= 3)
            ? *std::max_element(bodyRights.begin(), bodyRights.end())
            : percentileValue(bodyRights, 0.90f);
        st.colWidth = (std::max)(1.0f, st.colRight - st.colLeft);
        // 40% 分位数对“少量段落空隙混入常规行距”更鲁棒，能准确锁定正文行距基线
        st.medianGap = gaps.empty()
            ? (st.medianH * 0.25f)
            : percentileValue(gaps, gaps.size() >= 2 ? 0.40f : 0.50f);
        statsMap.emplace(regionId, st);
    }
    return statsMap;
}

bool linesHaveUsableGeometry(const std::vector<OcrResult>& lines,
                             const std::vector<std::wstring>& wideLines) noexcept {
    size_t validBoxes = 0;
    for (size_t i = 0; i < lines.size(); ++i) {
        if (trimOcrLineView(wideLines[i]).empty()) continue;
        if (lines[i].box.width > 0 && lines[i].box.height > 0) {
            ++validBoxes;
            if (validBoxes >= 2) return true;
        }
    }
    return false;
}

} // namespace

bool alignRawTextWithOcrLines(std::string_view rawText,
                              const std::vector<OcrResult>& layoutLines,
                              std::vector<bool>* outExplicitBlankBefore) {
    if (outExplicitBlankBefore) outExplicitBlankBefore->assign(layoutLines.size(), false);
    if (layoutLines.empty()) return false;
    size_t matchedIdx = 0;
    bool sawBlank = false;
    size_t pos = 0;
    while (pos <= rawText.size()) {
        const size_t nl = rawText.find('\n', pos);
        std::string_view seg = (nl == std::string_view::npos)
            ? rawText.substr(pos)
            : rawText.substr(pos, nl - pos);
        if (!seg.empty() && seg.back() == '\r') seg.remove_suffix(1);
        if (seg.find_first_not_of(" \t\r") == std::string_view::npos) {
            sawBlank = true;
        } else {
            while (matchedIdx < layoutLines.size() &&
                   layoutLines[matchedIdx].text.find_first_not_of(" \t\r") == std::string::npos) {
                ++matchedIdx;
            }
            if (matchedIdx >= layoutLines.size() || layoutLines[matchedIdx].text != seg) {
                return false;
            }
            if (outExplicitBlankBefore) (*outExplicitBlankBefore)[matchedIdx] = sawBlank;
            ++matchedIdx;
            sawBlank = false;
        }
        if (nl == std::string_view::npos) break;
        pos = nl + 1;
    }
    while (matchedIdx < layoutLines.size() &&
           layoutLines[matchedIdx].text.find_first_not_of(" \t\r") == std::string::npos) {
        ++matchedIdx;
    }
    return matchedIdx == layoutLines.size();
}

OcrPageText collectOcrPageText(const std::vector<OcrResult>& lines,
                               const std::vector<OcrQrResult>& qrCodes,
                               bool trailingCrlf) {
    OcrPageText result;
    auto appendItems = [&](const auto& items) {
        for (const auto& item : items) {
            if (!trailingCrlf && !result.text.empty()) result.text += "\r\n";
            result.text += item.text;
            if (trailingCrlf) result.text += "\r\n";
        }
    };
    appendItems(lines);
    if (isOcrBody(result.text, OcrTextSource::Body)) {
        result.source = OcrTextSource::Body;
        return result;
    }
    result.text.clear();
    appendItems(qrCodes);
    if (!result.text.empty()) {
        result.source = OcrTextSource::QrCode;
    }
    return result;
}

std::wstring smartMergeParagraphsText(const std::wstring& rawMultiLineText,
                                      std::vector<int>* lineToParagraph) {
    if (lineToParagraph) lineToParagraph->clear();
    if (rawMultiLineText.empty()) return {};

    std::vector<std::wstring> lines;
    size_t pos = 0;
    while (pos <= rawMultiLineText.size()) {
        const size_t nl = rawMultiLineText.find(L'\n', pos);
        std::wstring seg = (nl == std::wstring::npos)
            ? rawMultiLineText.substr(pos)
            : rawMultiLineText.substr(pos, nl - pos);
        if (!seg.empty() && seg.back() == L'\r') seg.pop_back();
        lines.push_back(std::move(seg));
        if (nl == std::wstring::npos) break;
        pos = nl + 1;
    }
    if (lineToParagraph) lineToParagraph->assign(lines.size(), -1);
    if (lines.size() <= 1) {
        if (lineToParagraph && rawMultiLineText.find_first_not_of(L" \t\r") != std::wstring::npos) {
            lineToParagraph->front() = 0;
        }
        return rawMultiLineText;
    }

    size_t maxLen = 0;
    for (const auto& ln : lines) {
        if (ln.find(L'\t') == std::wstring::npos) maxLen = (std::max)(maxLen, ln.size());
    }

    std::wstring out;
    out.reserve(rawMultiLineText.size());
    bool pendingParagraphBreak = false;
    int paragraph = -1;
    size_t prevRawLen = 0;
    bool prevHadTab = false;
    bool prevWasHeading = false;

    for (size_t i = 0; i < lines.size(); ++i) {
        const std::wstring_view cur = trimOcrLineView(lines[i]);
        if (cur.empty()) {
            pendingParagraphBreak = !out.empty();
            prevRawLen = 0;
            prevHadTab = false;
            prevWasHeading = false;
            continue;
        }

        const bool curHasTab = (lines[i].find(L'\t') != std::wstring::npos);
        const bool curIsList = looksLikeListOrHeadingText(cur);
        const size_t leadingSpaces = lines[i].find_first_not_of(L' ');
        const bool indented = (leadingSpaces != std::wstring::npos && leadingSpaces >= 4) || cur.front() == L'　';
        // 保留表格两侧的空单元格及行首缩进，判断断词时仍使用去空白后的内容。
        const std::wstring_view displayed = (curHasTab || indented) ? std::wstring_view(lines[i]) : cur;

        if (out.empty() || pendingParagraphBreak) {
            if (pendingParagraphBreak) out += L"\n\n";
            ++paragraph;
            out.append(displayed.data(), displayed.size());
        } else if (prevHadTab || curHasTab || prevWasHeading) {
            ++paragraph;
            out += L'\n';
            out.append(displayed.data(), displayed.size());
        } else {
            const bool prevShortEnded = isSentenceTerminalPunctChar(out.back()) &&
                                        maxLen >= 16 && prevRawLen * 100 < maxLen * 68;
            const std::string outUtf8 = tools3000::core::WinUtils::wstringToUtf8(out);
            const std::string curUtf8 = tools3000::core::WinUtils::wstringToUtf8(std::wstring(cur));
            if (OcrEngine::shouldSeamlessJoinSoftWrappedJsonLine(outUtf8, curUtf8)) {
                out.append(cur.data(), cur.size());
            } else if (curIsList || indented || prevShortEnded) {
                ++paragraph;
                out += L'\n';
                out.append(displayed.data(), displayed.size());
            } else {
                appendSmartJoinedSegment(out, cur);
            }
        }

        if (lineToParagraph) (*lineToParagraph)[i] = paragraph;
        pendingParagraphBreak = false;
        prevRawLen = cur.size();
        prevHadTab = curHasTab;
        prevWasHeading = (cur.front() == L'#');
    }

    return out;
}

std::wstring smartMergeParagraphsWithLayout(const std::vector<OcrResult>& lines,
                                            std::vector<int>* lineToParagraph,
                                            const std::vector<bool>* explicitBlankBefore) {
    if (lineToParagraph) lineToParagraph->assign(lines.size(), -1);
    if (lines.empty()) return {};

    std::vector<std::wstring> wideLines;
    wideLines.reserve(lines.size());
    for (const auto& ln : lines) {
        std::wstring w = tools3000::core::WinUtils::utf8ToWstring(ln.text);
        if (!w.empty() && w.back() == L'\r') w.pop_back();
        wideLines.push_back(std::move(w));
    }

    if (!linesHaveUsableGeometry(lines, wideLines)) {
        std::wstring joined;
        for (size_t i = 0; i < wideLines.size(); ++i) {
            if (i > 0) {
                joined += (explicitBlankBefore && i < explicitBlankBefore->size() && (*explicitBlankBefore)[i])
                    ? L"\n\n"
                    : L"\n";
            }
            joined += wideLines[i];
        }
        std::vector<int> textMap;
        std::wstring merged = smartMergeParagraphsText(joined, lineToParagraph ? &textMap : nullptr);
        if (lineToParagraph) {
            size_t physIdx = 0;
            for (size_t i = 0; i < wideLines.size(); ++i) {
                if (i > 0 && explicitBlankBefore && i < explicitBlankBefore->size() && (*explicitBlankBefore)[i]) {
                    ++physIdx; // 跳过插入的显式空行
                }
                if (physIdx < textMap.size()) {
                    (*lineToParagraph)[i] = textMap[physIdx];
                }
                ++physIdx;
            }
        }
        return merged;
    }

    const auto regionStats = analyzeRegionGeometries(lines, wideLines);

    std::wstring out;
    int paragraph = -1;
    size_t prevIdx = static_cast<size_t>(-1);
    bool prevHadTab = false;
    bool prevWasHeading = false;

    for (size_t i = 0; i < lines.size(); ++i) {
        const std::wstring_view cur = trimOcrLineView(wideLines[i]);
        if (cur.empty()) continue;

        const bool curHasTab = (wideLines[i].find(L'\t') != std::wstring::npos);
        const bool curIsList = looksLikeListOrHeadingText(cur);
        const size_t leadingSpaces = wideLines[i].find_first_not_of(L' ');
        const bool textIndented =
            (leadingSpaces != std::wstring::npos && leadingSpaces >= 4) || cur.front() == L'　';
        const std::wstring_view displayed =
            (curHasTab || textIndented) ? std::wstring_view(wideLines[i]) : cur;

        const auto stIt = regionStats.find(lines[i].layoutRegionId);
        const bool hasRegionStats = (stIt != regionStats.end());
        const RegionGeometryStats st = hasRegionStats ? stIt->second : RegionGeometryStats{};
        const cv::Rect& curBox = lines[i].box;
        const bool curHasBox = (curBox.width > 0 && curBox.height > 0);

        bool curIsLargeHeading = false;
        bool curIsCenteredHeading = false;
        if (hasRegionStats && curHasBox) {
            curIsLargeHeading =
                (st.validCount >= 2 && st.colWidth >= st.medianH * 4.0f &&
                 static_cast<float>(curBox.height) > st.medianH * 1.28f);
            if (st.bodyCount >= 3 && st.colWidth >= st.medianH * 8.0f &&
                static_cast<float>(curBox.width) < st.colWidth * 0.72f) {
                const float leftMargin = static_cast<float>(curBox.x) - st.colLeft;
                const float rightMargin = st.colRight - static_cast<float>(curBox.x + curBox.width);
                const float symmetryTol = (std::max)(st.medianH * 1.5f, st.colWidth * 0.14f);
                curIsCenteredHeading =
                    (leftMargin >= st.medianH * 1.8f && rightMargin >= st.medianH * 1.8f &&
                     std::abs(leftMargin - rightMargin) <= symmetryTol);
            }
        }
        const bool curIsHeading = (cur.front() == L'#') || curIsLargeHeading || curIsCenteredHeading;

        const bool explicitBlank =
            (explicitBlankBefore != nullptr && i < explicitBlankBefore->size() && (*explicitBlankBefore)[i]);

        if (out.empty()) {
            ++paragraph;
            out.append(displayed.data(), displayed.size());
        } else {
            const auto& prevLine = lines[prevIdx];
            const cv::Rect& prevBox = prevLine.box;
            const bool prevHasBox = (prevBox.width > 0 && prevBox.height > 0);
            const bool crossRegion = (lines[i].layoutRegionId != prevLine.layoutRegionId);

            bool hasVisualParagraphGap = false;
            bool geomFirstLineIndent = false;
            bool prevEndedShortGeom = false;
            if (!crossRegion && hasRegionStats && curHasBox && prevHasBox) {
                const float dy = static_cast<float>(curBox.y - (prevBox.y + prevBox.height));
                hasVisualParagraphGap =
                    (dy >= (std::max)(st.medianGap * 2.15f, st.medianH * 0.58f)) &&
                    ((dy - st.medianGap) >= (std::max)(4.0f, st.medianH * 0.28f));

                if (st.colWidth >= st.medianH * 6.0f) {
                    const float curIndent = static_cast<float>(curBox.x) - st.colLeft;
                    const float stepIndent = static_cast<float>(curBox.x - prevBox.x);
                    geomFirstLineIndent =
                        (!curIsCenteredHeading) &&
                        (curIndent >= st.medianH * 1.35f) &&
                        (stepIndent >= st.medianH * 0.85f);

                    const float prevRightGap = st.colRight - static_cast<float>(prevBox.x + prevBox.width);
                    const bool prevReachedEdge =
                        prevRightGap <= (std::max)(st.medianH * 2.2f, st.colWidth * 0.18f);
                    prevEndedShortGeom =
                        (!prevReachedEdge) && isSentenceTerminalPunctChar(out.back());
                }
            }

            if (explicitBlank || crossRegion) {
                ++paragraph;
                out += L"\n\n";
                out.append(displayed.data(), displayed.size());
            } else if (prevHadTab || curHasTab) {
                ++paragraph;
                out += L'\n';
                out.append(displayed.data(), displayed.size());
            } else if (hasVisualParagraphGap) {
                ++paragraph;
                out += L"\n\n";
                out.append(displayed.data(), displayed.size());
            } else if (prevWasHeading || curIsHeading) {
                ++paragraph;
                out += L'\n';
                out.append(displayed.data(), displayed.size());
            } else {
                const std::string outUtf8 = tools3000::core::WinUtils::wstringToUtf8(out);
                const std::string curUtf8 = tools3000::core::WinUtils::wstringToUtf8(std::wstring(cur));
                if (OcrEngine::shouldSeamlessJoinSoftWrappedJsonLine(
                        outUtf8, curUtf8,
                        prevHasBox ? &prevBox : nullptr,
                        curHasBox ? &curBox : nullptr)) {
                    out.append(cur.data(), cur.size());
                } else if (curIsList || textIndented || geomFirstLineIndent || prevEndedShortGeom) {
                    ++paragraph;
                    out += L'\n';
                    out.append(displayed.data(), displayed.size());
                } else {
                    appendSmartJoinedSegment(out, cur);
                }
            }
        }

        if (lineToParagraph) (*lineToParagraph)[i] = paragraph;
        prevIdx = i;
        prevHadTab = curHasTab;
        prevWasHeading = curIsHeading;
    }

    return out;
}

std::wstring formatTextForLineBreakModeWithMap(const std::wstring& rawMultiLineText,
                                               std::string_view mode,
                                               std::vector<int>* lineToParagraph) {
    if (lineToParagraph) lineToParagraph->clear();
    if (rawMultiLineText.empty()) return {};
    const std::string normalized = OcrEngine::normalizeLineBreakMode(mode);

    if (normalized == OcrEngine::kLineBreakModePreserve) {
        if (lineToParagraph) {
            size_t pos = 0;
            int row = 0;
            while (pos <= rawMultiLineText.size()) {
                const size_t nl = rawMultiLineText.find(L'\n', pos);
                std::wstring_view seg = (nl == std::wstring::npos)
                    ? std::wstring_view(rawMultiLineText).substr(pos)
                    : std::wstring_view(rawMultiLineText).substr(pos, nl - pos);
                if (!seg.empty() && seg.back() == L'\r') seg.remove_suffix(1);
                lineToParagraph->push_back(seg.empty() ? -1 : row++);
                if (nl == std::wstring::npos) break;
                pos = nl + 1;
            }
        }
        return rawMultiLineText;
    }

    if (normalized == OcrEngine::kLineBreakModeSmartMerge) {
        return smartMergeParagraphsText(rawMultiLineText, lineToParagraph);
    }

    // single_line：将全部换行折成单行并去首尾冗余空白，中/日/韩等 CJK 折行直连，英文/数字补单空格
    std::wstring out;
    out.reserve(rawMultiLineText.size());
    size_t pos = 0;
    while (pos <= rawMultiLineText.size()) {
        const size_t sep = rawMultiLineText.find_first_of(L"\r\n", pos);
        const std::wstring_view cur = trimOcrLineView(
            sep == std::wstring::npos
                ? std::wstring_view(rawMultiLineText).substr(pos)
                : std::wstring_view(rawMultiLineText).substr(pos, sep - pos));
        if (lineToParagraph) {
            lineToParagraph->push_back(cur.empty() ? -1 : 0);
        }
        if (!cur.empty()) {
            if (out.empty()) {
                out.append(cur.data(), cur.size());
            } else {
                const std::string outUtf8 = tools3000::core::WinUtils::wstringToUtf8(out);
                const std::string curUtf8 = tools3000::core::WinUtils::wstringToUtf8(std::wstring(cur));
                if (OcrEngine::shouldSeamlessJoinSoftWrappedJsonLine(outUtf8, curUtf8)) {
                    out.append(cur.data(), cur.size());
                } else {
                    appendSmartJoinedSegment(out, cur);
                }
            }
        }
        if (sep == std::wstring::npos) break;
        pos = sep + 1;
        if (rawMultiLineText[sep] == L'\r' && pos < rawMultiLineText.size() && rawMultiLineText[pos] == L'\n') {
            ++pos;
        }
    }
    return out;
}

std::wstring formatLayoutForLineBreakModeWithMap(const std::vector<OcrResult>& lines,
                                                 std::string_view mode,
                                                 std::vector<int>* lineToParagraph,
                                                 const std::vector<bool>* explicitBlankBefore) {
    if (lineToParagraph) lineToParagraph->assign(lines.size(), -1);
    if (lines.empty()) return {};
    const std::string normalized = OcrEngine::normalizeLineBreakMode(mode);

    if (normalized == OcrEngine::kLineBreakModeSmartMerge) {
        return smartMergeParagraphsWithLayout(lines, lineToParagraph, explicitBlankBefore);
    }

    std::wstring out;
    if (normalized == OcrEngine::kLineBreakModePreserve) {
        int row = 0;
        for (size_t i = 0; i < lines.size(); ++i) {
            std::wstring w = tools3000::core::WinUtils::utf8ToWstring(lines[i].text);
            if (!w.empty() && w.back() == L'\r') w.pop_back();
            if (i > 0) {
                out += (explicitBlankBefore && i < explicitBlankBefore->size() && (*explicitBlankBefore)[i])
                    ? L"\r\n\r\n"
                    : L"\r\n";
            }
            out += w;
            if (lineToParagraph) {
                (*lineToParagraph)[i] = w.empty() ? -1 : row++;
            }
        }
        return out;
    }

    // single_line：全部非空行折叠为第 0 行
    for (size_t i = 0; i < lines.size(); ++i) {
        std::wstring w = tools3000::core::WinUtils::utf8ToWstring(lines[i].text);
        const std::wstring_view cur = trimOcrLineView(w);
        if (cur.empty()) continue;
        if (lineToParagraph) (*lineToParagraph)[i] = 0;
        if (out.empty()) {
            out.append(cur.data(), cur.size());
        } else {
            const std::string outUtf8 = tools3000::core::WinUtils::wstringToUtf8(out);
            const std::string curUtf8 = tools3000::core::WinUtils::wstringToUtf8(std::wstring(cur));
            if (OcrEngine::shouldSeamlessJoinSoftWrappedJsonLine(outUtf8, curUtf8)) {
                out.append(cur.data(), cur.size());
            } else {
                appendSmartJoinedSegment(out, cur);
            }
        }
    }
    return out;
}

std::string formatOcrTextForClipboardWithSource(const std::string& raw,
                                                OcrTextSource source,
                                                std::string_view lineBreakMode,
                                                const std::vector<OcrResult>* layoutLines) {
    if (!isOcrBody(raw, source)) return raw;
    const std::string normalized = OcrEngine::normalizeLineBreakMode(lineBreakMode);
    if (normalized == OcrEngine::kLineBreakModePreserve) return raw;
    std::vector<bool> explicitBlank;
    if (layoutLines != nullptr && !layoutLines->empty() &&
        normalized == OcrEngine::kLineBreakModeSmartMerge &&
        alignRawTextWithOcrLines(raw, *layoutLines, &explicitBlank)) {
        return tools3000::core::WinUtils::wstringToUtf8(
            smartMergeParagraphsWithLayout(*layoutLines, nullptr, &explicitBlank));
    }
    return OcrEngine::formatTextForLineBreakModeUtf8(raw, normalized);
}

bool copyOcrTextToClipboard(const std::string& raw,
                            OcrTextSource source,
                            const std::vector<OcrResult>* layoutLines) {
    if (raw.empty()) return false;
    const std::string formatted = formatOcrTextForClipboardWithSource(
        raw, source, OcrEngine::loadConfiguredLineBreakMode(), layoutLines);
    if (formatted.empty()) return false;
    return tools3000::core::WinUtils::copyToClipboard(formatted);
}

bool OcrEngine::shouldSeamlessJoinSoftWrappedJsonLine(
    std::string_view accumulatedText,
    std::string_view nextLineText,
    const cv::Rect* prevBox,
    const cv::Rect* nextBox) noexcept {
    if (accumulatedText.empty() || nextLineText.empty()) {
        return false;
    }

    // 1. 物理同栏邻接校验（避免把左栏底行与右栏顶行或跨越大幅留白的无关文本误粘）
    if (prevBox != nullptr && nextBox != nullptr &&
        prevBox->width > 0 && prevBox->height > 0 &&
        nextBox->width > 0 && nextBox->height > 0) {
        const int maxH = (std::max)(prevBox->height, nextBox->height);
        if (nextBox->y < prevBox->y - maxH / 2) {
            return false;
        }
        const int verticalGap = nextBox->y - (prevBox->y + prevBox->height);
        const int maxGap = (std::max)(22, static_cast<int>(std::lround(static_cast<float>(maxH) * 2.4f)));
        if (verticalGap > maxGap) {
            return false;
        }
        const int hOverlap = (std::min)(prevBox->x + prevBox->width, nextBox->x + nextBox->width) -
                             (std::max)(prevBox->x, nextBox->x);
        if (hOverlap <= 0) {
            return false;
        }
    }

    auto isJsonKeyStart = [](std::string_view s, size_t start) noexcept -> bool {
        if (start >= s.size() || s[start] != '"') return false;
        size_t j = start + 1;
        size_t keyLen = 0;
        while (j < s.size() && s[j] != '"' && s[j] != '\r' && s[j] != '\n') {
            const unsigned char ch = static_cast<unsigned char>(s[j]);
            if (ch < 0x20) return false;
            ++j;
            ++keyLen;
            if (keyLen > 96) return false;
        }
        if (keyLen == 0 || j >= s.size() || s[j] != '"') return false;
        size_t k = j + 1;
        while (k < s.size() && (s[k] == ' ' || s[k] == '\t')) ++k;
        return (k < s.size() && s[k] == ':');
    };

    // 2. 精确双引号状态机（跳过 \" / \\ 转义），仅当处于未闭合 JSON 字符串且具备 JSON 语法上下文时触发
    bool inString = false;
    bool escaped = false;
    bool hasJsonContext = false;
    bool lastOpenAfterJsonPunct = false;
    char lastNonSpaceOutside = '\0';

    for (size_t i = 0; i < accumulatedText.size(); ++i) {
        const char ch = accumulatedText[i];
        if (inString) {
            if (escaped) {
                escaped = false;
                continue;
            }
            if (ch == '\\') {
                escaped = true;
                continue;
            }
            if (ch == '"') {
                inString = false;
                lastNonSpaceOutside = '"';
            }
            continue;
        }

        if (ch == '"') {
            if (!hasJsonContext && isJsonKeyStart(accumulatedText, i)) {
                hasJsonContext = true;
            }
            lastOpenAfterJsonPunct = (lastNonSpaceOutside == ':' ||
                                      lastNonSpaceOutside == ',' ||
                                      lastNonSpaceOutside == '[' ||
                                      lastNonSpaceOutside == '{');
            inString = true;
            escaped = false;
            continue;
        }

        if (ch == ':' && lastNonSpaceOutside == '"') {
            hasJsonContext = true;
        }
        if (ch != ' ' && ch != '\t' && ch != '\r' && ch != '\n') {
            lastNonSpaceOutside = ch;
        }
    }

    if (inString && (hasJsonContext || lastOpenAfterJsonPunct)) {
        // 3. 防呆护栏：若前一行实际因 OCR 漏掉闭合引号，而 nextLineText 已直接以新的 JSON 键 `"Key":` 开头，严禁误合并
        size_t nextStart = 0;
        while (nextStart < nextLineText.size() &&
               (nextLineText[nextStart] == ' ' || nextLineText[nextStart] == '\t')) {
            ++nextStart;
        }
        if (nextStart < nextLineText.size() && !isJsonKeyStart(nextLineText, nextStart)) {
            return true;
        }
        return false;
    }

    // 4. 通用软折行续接扩展：长 URL (`https://...`) 与 Windows 本地/UNC 文件路径 (`C:\...` / `\\host\...`) 跨行折断
    {
        size_t lastNl = accumulatedText.find_last_of("\r\n");
        std::string_view prevLine = (lastNl == std::string_view::npos)
            ? accumulatedText
            : accumulatedText.substr(lastNl + 1);
        while (!prevLine.empty() && (prevLine.back() == ' ' || prevLine.back() == '\t')) {
            prevLine.remove_suffix(1);
        }
        std::string_view nextTrim = nextLineText;
        while (!nextTrim.empty() && (nextTrim.front() == ' ' || nextTrim.front() == '\t')) {
            nextTrim.remove_prefix(1);
        }
        while (!nextTrim.empty() && (nextTrim.back() == ' ' || nextTrim.back() == '\t')) {
            nextTrim.remove_suffix(1);
        }
        if (prevLine.empty() || nextTrim.empty() || nextTrim.find('\t') != std::string_view::npos) {
            return false;
        }

        const size_t lastSpace = prevLine.find_last_of(" \t");
        const std::string_view prevTailToken = (lastSpace == std::string_view::npos)
            ? prevLine
            : prevLine.substr(lastSpace + 1);

        auto startsWithCaseInsensitive = [](std::string_view s, std::string_view prefix) noexcept -> bool {
            if (s.size() < prefix.size()) return false;
            for (size_t i = 0; i < prefix.size(); ++i) {
                const unsigned char a = static_cast<unsigned char>(s[i]);
                const unsigned char b = static_cast<unsigned char>(prefix[i]);
                const unsigned char la = (a >= 'A' && a <= 'Z') ? static_cast<unsigned char>(a + 32) : a;
                const unsigned char lb = (b >= 'A' && b <= 'Z') ? static_cast<unsigned char>(b + 32) : b;
                if (la != lb) return false;
            }
            return true;
        };

        auto isUrlChar = [](unsigned char c) noexcept -> bool {
            return (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') ||
                   c == '/' || c == ':' || c == '.' || c == '-' || c == '_' || c == '?' ||
                   c == '&' || c == '=' || c == '%' || c == '#' || c == '~' || c == '+' ||
                   c == '@' || c == '!' || c == '$' || c == ',' || c == ';' || c == '(' || c == ')';
        };

        // 4a. 长 URL 软折行（如 https://host/a/b/ + c/d?x=1），严禁合并两条独立的 URL
        const bool prevIsUrl =
            startsWithCaseInsensitive(prevTailToken, "https://") ||
            startsWithCaseInsensitive(prevTailToken, "http://");
        const bool nextStartsNewUrl =
            startsWithCaseInsensitive(nextTrim, "https://") ||
            startsWithCaseInsensitive(nextTrim, "http://");
        if (prevIsUrl && !nextStartsNewUrl && nextTrim.find(' ') == std::string_view::npos) {
            bool allUrlChars = true;
            bool nextHasUrlPunct = false;
            for (char ch : nextTrim) {
                const unsigned char uc = static_cast<unsigned char>(ch);
                if (!isUrlChar(uc)) {
                    allUrlChars = false;
                    break;
                }
                if (uc == '/' || uc == '?' || uc == '&' || uc == '=' || uc == '%' || uc == '#' || uc == '.') {
                    nextHasUrlPunct = true;
                }
            }
            const char tailCh = prevTailToken.back();
            const bool prevEndsWithUrlDelim =
                tailCh == '/' || tailCh == '?' || tailCh == '&' || tailCh == '=' ||
                tailCh == '%' || tailCh == '#' || tailCh == '-' || tailCh == '_';
            if (allUrlChars && (prevEndsWithUrlDelim || (prevTailToken.size() >= 28 && nextHasUrlPunct))) {
                return true;
            }
        }

        // 4b. Windows 本地/UNC 文件路径在反斜杠 `\` 后软折行（如 C:\repo\Tools3000\ + build\Tools3000.exe）
        const bool prevIsWinPath =
            (prevTailToken.size() >= 4 &&
             ((prevTailToken[0] >= 'A' && prevTailToken[0] <= 'Z') || (prevTailToken[0] >= 'a' && prevTailToken[0] <= 'z')) &&
             prevTailToken[1] == ':' && prevTailToken[2] == '\\') ||
            (prevTailToken.size() >= 4 && prevTailToken[0] == '\\' && prevTailToken[1] == '\\');
        const bool nextStartsNewWinPath =
            (nextTrim.size() >= 3 &&
             ((nextTrim[0] >= 'A' && nextTrim[0] <= 'Z') || (nextTrim[0] >= 'a' && nextTrim[0] <= 'z')) &&
             nextTrim[1] == ':' && nextTrim[2] == '\\') ||
            (nextTrim.size() >= 2 && nextTrim[0] == '\\' && nextTrim[1] == '\\');
        if (prevIsWinPath && prevTailToken.back() == '\\' && !nextStartsNewWinPath && !nextStartsNewUrl &&
            nextTrim.front() != '\\' && nextTrim.front() != '"') {
            return true;
        }
    }

    return false;
}

} // namespace tools3000::ocr
