#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// OcrCrossBlockDedupPolicy — 跨相邻独立检测框边界重叠字符去重纯策略头 (SSOT)
//
// 根因背景 (GitHub Issue #559):
//   DBNet 文本检测在紧邻的正文块与彩色胶囊标签/相邻独立块间各自执行 unclip 膨胀后，
//   右侧检测框的左边界常吃进左侧框的末尾 1~3 个字符（如「好的弹出尺寸」+「寸bug」）。
//   本策略在原子文本块形成后、进入最终版面聚类与行拼装前，对同一水平视觉带内相邻块的
//   首尾 1~3 个 UTF-8 码点执行「文本严格一致 + 原图 charBox 物理空间重叠」双重校验，
//   精准剥离侵入侧重复边界字并 1:1 同步更新文本、charBoxes 与紧致外包围盒，同时 100%
//   保护像素不重叠的合法叠词（如「尺寸」「人人」「刚刚」）。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_OCR_OCRCROSSBLOCKDEDUPPOLICY_H
#define TOOLS3000_OCR_OCRCROSSBLOCKDEDUPPOLICY_H

#include <opencv2/core.hpp>

#include <algorithm>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <limits>
#include <numeric>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

namespace tools3000::ocr {

class OcrCrossBlockDedupPolicy {
public:
    /// 跨框边界单次最多检查的连续重叠字符数（1~3 个 UTF-8 码点）
    static constexpr size_t kMaxBoundaryChars = 3;
    /// 同一水平视觉带所需的最小块级纵向重叠比例（相对较矮块高度）
    static constexpr float kMinBlockVerticalOverlapRatio = 0.45f;
    /// 重叠字符盒所需的最小字符级纵向重叠比例（相对较矮字符高度）
    static constexpr float kMinCharVerticalOverlapRatio = 0.45f;
    /// 重叠字符盒判定阈值 A：水平重叠 >= 0.35 * min(w1, w2)
    static constexpr float kMinCharHorizOverlapRatio = 0.35f;
    /// 重叠字符盒判定阈值 B：水平中心距 <= 0.65 * avgCharW（数学上蕴含正向空间交集，天然免疫非重叠叠词）
    static constexpr float kMaxCharCenterDistRatio = 0.65f;
    /// 块级快速剪枝：相邻块最大水平间隙倍率（相对较大块高度）
    static constexpr float kMaxBlockGapHeightMultiplier = 1.5f;
    /// 块级快速剪枝：最小水平间隙容差（像素）
    static constexpr float kMinBlockGapPrunePx = 12.0f;
    /// 内部字符紧贴度判定最小像素优势
    static constexpr float kInnerGapAdvantageMinPx = 2.5f;
    /// 内部字符紧贴度判定相对字高比例优势
    static constexpr float kInnerGapAdvantageHeightRatio = 0.18f;
    /// 置信度优先判定阈值
    static constexpr float kConfidenceAdvantageEpsilon = 0.08f;

    struct Utf8Char {
        std::string bytes;
        uint32_t codepoint = 0;
    };

    enum class ScriptKind : uint8_t {
        Other = 0,
        Cjk = 1,
        Latin = 2,
        Digit = 3,
    };

    /// 将 UTF-8 文本解码为按码点对齐的字节片段与 Unicode 码点序列
    static std::vector<Utf8Char> decodeUtf8Chars(std::string_view utf8) {
        std::vector<Utf8Char> out;
        out.reserve(utf8.size());
        size_t i = 0;
        const size_t n = utf8.size();
        while (i < n) {
            const unsigned char c0 = static_cast<unsigned char>(utf8[i]);
            size_t len = 1;
            uint32_t cp = c0;
            if ((c0 & 0x80u) == 0u) {
                len = 1;
                cp = c0;
            } else if ((c0 & 0xE0u) == 0xC0u && i + 1 < n &&
                       (static_cast<unsigned char>(utf8[i + 1]) & 0xC0u) == 0x80u) {
                len = 2;
                cp = ((static_cast<uint32_t>(c0) & 0x1Fu) << 6) |
                     (static_cast<uint32_t>(static_cast<unsigned char>(utf8[i + 1])) & 0x3Fu);
            } else if ((c0 & 0xF0u) == 0xE0u && i + 2 < n &&
                       (static_cast<unsigned char>(utf8[i + 1]) & 0xC0u) == 0x80u &&
                       (static_cast<unsigned char>(utf8[i + 2]) & 0xC0u) == 0x80u) {
                len = 3;
                cp = ((static_cast<uint32_t>(c0) & 0x0Fu) << 12) |
                     ((static_cast<uint32_t>(static_cast<unsigned char>(utf8[i + 1])) & 0x3Fu) << 6) |
                     (static_cast<uint32_t>(static_cast<unsigned char>(utf8[i + 2])) & 0x3Fu);
            } else if ((c0 & 0xF8u) == 0xF0u && i + 3 < n &&
                       (static_cast<unsigned char>(utf8[i + 1]) & 0xC0u) == 0x80u &&
                       (static_cast<unsigned char>(utf8[i + 2]) & 0xC0u) == 0x80u &&
                       (static_cast<unsigned char>(utf8[i + 3]) & 0xC0u) == 0x80u) {
                len = 4;
                cp = ((static_cast<uint32_t>(c0) & 0x07u) << 18) |
                     ((static_cast<uint32_t>(static_cast<unsigned char>(utf8[i + 1])) & 0x3Fu) << 12) |
                     ((static_cast<uint32_t>(static_cast<unsigned char>(utf8[i + 2])) & 0x3Fu) << 6) |
                     (static_cast<uint32_t>(static_cast<unsigned char>(utf8[i + 3])) & 0x3Fu);
            }
            out.push_back(Utf8Char{std::string(utf8.substr(i, len)), cp});
            i += len;
        }
        return out;
    }

    static bool isSpaceCodepoint(uint32_t cp) noexcept {
        return cp == 0x20u || cp == 0x09u || cp == 0x0Au || cp == 0x0Du ||
               cp == 0x00A0u || cp == 0x3000u;
    }

    static ScriptKind classifyScript(uint32_t cp) noexcept {
        if ((cp >= 0x3400u && cp <= 0x4DBFu) ||
            (cp >= 0x4E00u && cp <= 0x9FFFu) ||
            (cp >= 0x3040u && cp <= 0x30FFu) ||
            (cp >= 0xAC00u && cp <= 0xD7AFu) ||
            (cp >= 0xF900u && cp <= 0xFAFFu) ||
            (cp >= 0x20000u && cp <= 0x2A6DFu)) {
            return ScriptKind::Cjk;
        }
        if ((cp >= static_cast<uint32_t>('A') && cp <= static_cast<uint32_t>('Z')) ||
            (cp >= static_cast<uint32_t>('a') && cp <= static_cast<uint32_t>('z')) ||
            (cp >= 0x00C0u && cp <= 0x024Fu)) {
            return ScriptKind::Latin;
        }
        if ((cp >= static_cast<uint32_t>('0') && cp <= static_cast<uint32_t>('9')) ||
            (cp >= 0xFF10u && cp <= 0xFF19u)) {
            return ScriptKind::Digit;
        }
        return ScriptKind::Other;
    }

    static bool sameWordScript(uint32_t a, uint32_t b) noexcept {
        const ScriptKind ka = classifyScript(a);
        return ka != ScriptKind::Other && ka == classifyScript(b);
    }

    /// 校验两个字符的原图物理像素包围盒是否满足 DBNet 扩框重复识别的空间重叠条件
    static bool areCharBoxesSpatiallyOverlapping(const cv::Rect& r1, const cv::Rect& r2) noexcept {
        if (r1.width <= 0 || r1.height <= 0 || r2.width <= 0 || r2.height <= 0) {
            return false;
        }
        const int h1 = r1.height;
        const int h2 = r2.height;
        const int minH = (std::min)(h1, h2);
        const int ovY = (std::min)(r1.y + h1, r2.y + h2) - (std::max)(r1.y, r2.y);
        if (static_cast<float>(ovY) < kMinCharVerticalOverlapRatio * static_cast<float>(minH)) {
            return false;
        }

        const int w1 = r1.width;
        const int w2 = r2.width;
        const int minW = (std::min)(w1, w2);
        const int ovX = (std::min)(r1.x + w1, r2.x + w2) - (std::max)(r1.x, r2.x);
        if (static_cast<float>(ovX) >= kMinCharHorizOverlapRatio * static_cast<float>(minW)) {
            return true;
        }

        const float cx1 = static_cast<float>(r1.x) + static_cast<float>(w1) * 0.5f;
        const float cx2 = static_cast<float>(r2.x) + static_cast<float>(w2) * 0.5f;
        const float avgW = static_cast<float>(w1 + w2) * 0.5f;
        return std::abs(cx1 - cx2) <= kMaxCharCenterDistRatio * avgW;
    }

    /// 计算非空字符盒列表的紧致外包围盒
    static cv::Rect computeTightBox(const std::vector<cv::Rect>& charBoxes,
                                    const cv::Rect& fallback) noexcept {
        if (charBoxes.empty()) return cv::Rect{};
        int x1 = (std::numeric_limits<int>::max)();
        int y1 = (std::numeric_limits<int>::max)();
        int x2 = (std::numeric_limits<int>::min)();
        int y2 = (std::numeric_limits<int>::min)();
        for (const auto& cb : charBoxes) {
            x1 = (std::min)(x1, cb.x);
            y1 = (std::min)(y1, cb.y);
            x2 = (std::max)(x2, cb.x + (std::max)(1, cb.width));
            y2 = (std::max)(y2, cb.y + (std::max)(1, cb.height));
        }
        if (x1 > x2 || y1 > y2) return fallback;
        return cv::Rect(x1, y1, (std::max)(1, x2 - x1), (std::max)(1, y2 - y1));
    }

    /// 对块集合就地执行跨相邻独立检测框边界重叠字符去重，返回实际发生剥离的相邻块对次数。
    /// 支持任何携带 (utf8 或 text)、box、charBoxes、confidence 字段的块类型（如 AtomicLayoutBlock / OcrResult）。
    template <typename BlockT, typename OnUpdatedFn>
    static size_t deduplicateBlocks(std::vector<BlockT>& blocks, OnUpdatedFn&& onUpdated) {
        if (blocks.size() < 2) return 0;

        auto textOf = [](BlockT& blk) -> std::string& {
            if constexpr (requires { blk.utf8; }) {
                return blk.utf8;
            } else {
                return blk.text;
            }
        };

        struct WorkState {
            std::vector<Utf8Char> chars;
            bool eligible = false;
            bool removed = false;
        };

        std::vector<WorkState> states(blocks.size());
        for (size_t i = 0; i < blocks.size(); ++i) {
            const std::string& t = textOf(blocks[i]);
            if (t.empty() || blocks[i].box.width <= 0 || blocks[i].box.height <= 0) continue;
            states[i].chars = decodeUtf8Chars(t);
            if (!states[i].chars.empty() && blocks[i].charBoxes.size() == states[i].chars.size()) {
                states[i].eligible = true;
            }
        }

        // 按原图 (x, y) 排序建立扫描顺序，确保左块在右块前处理且单调收敛
        std::vector<size_t> order(blocks.size());
        std::iota(order.begin(), order.end(), 0);
        std::sort(order.begin(), order.end(), [&blocks](size_t a, size_t b) {
            if (blocks[a].box.x != blocks[b].box.x) return blocks[a].box.x < blocks[b].box.x;
            if (blocks[a].box.y != blocks[b].box.y) return blocks[a].box.y < blocks[b].box.y;
            return blocks[a].box.width < blocks[b].box.width;
        });

        auto syncBlockFromState = [&](size_t idx) {
            auto& blk = blocks[idx];
            auto& st = states[idx];
            if (st.chars.empty() || blk.charBoxes.empty()) {
                textOf(blk).clear();
                blk.charBoxes.clear();
                blk.box = cv::Rect{};
                st.chars.clear();
                st.eligible = false;
                st.removed = true;
                onUpdated(blk);
                return;
            }
            std::string rebuilt;
            size_t totalBytes = 0;
            for (const auto& ch : st.chars) totalBytes += ch.bytes.size();
            rebuilt.reserve(totalBytes);
            for (const auto& ch : st.chars) rebuilt += ch.bytes;
            textOf(blk) = std::move(rebuilt);
            blk.box = computeTightBox(blk.charBoxes, blk.box);
            onUpdated(blk);
        };

        auto trimTrailingSpaces = [&](size_t idx) {
            auto& st = states[idx];
            auto& cboxes = blocks[idx].charBoxes;
            while (!st.chars.empty() && !cboxes.empty() && isSpaceCodepoint(st.chars.back().codepoint)) {
                st.chars.pop_back();
                cboxes.pop_back();
            }
        };

        auto trimLeadingSpaces = [&](size_t idx) {
            auto& st = states[idx];
            auto& cboxes = blocks[idx].charBoxes;
            size_t lead = 0;
            while (lead < st.chars.size() && lead < cboxes.size() &&
                   isSpaceCodepoint(st.chars[lead].codepoint)) {
                ++lead;
            }
            if (lead > 0) {
                st.chars.erase(st.chars.begin(), st.chars.begin() + static_cast<std::ptrdiff_t>(lead));
                cboxes.erase(cboxes.begin(), cboxes.begin() + static_cast<std::ptrdiff_t>(lead));
            }
        };

        size_t dedupCount = 0;

        for (size_t oi = 0; oi < order.size(); ++oi) {
            const size_t rawA = order[oi];
            if (!states[rawA].eligible || states[rawA].removed) continue;

            for (size_t oj = oi + 1; oj < order.size(); ++oj) {
                if (!states[rawA].eligible || states[rawA].removed) break;
                const size_t rawB = order[oj];
                if (!states[rawB].eligible || states[rawB].removed) continue;

                // 确定实时左右相对位置
                size_t idxL = rawA;
                size_t idxR = rawB;
                const cv::Rect& bA = blocks[idxL].box;
                const cv::Rect& bB = blocks[idxR].box;
                const float cxA = static_cast<float>(bA.x) + static_cast<float>(bA.width) * 0.5f;
                const float cxB = static_cast<float>(bB.x) + static_cast<float>(bB.width) * 0.5f;
                if (bA.x > bB.x || (bA.x == bB.x && cxA > cxB)) {
                    std::swap(idxL, idxR);
                }

                const cv::Rect& boxL = blocks[idxL].box;
                const cv::Rect& boxR = blocks[idxR].box;
                if (boxL.width <= 0 || boxL.height <= 0 || boxR.width <= 0 || boxR.height <= 0) {
                    continue;
                }

                // 1. 同一水平视觉带纵向重叠校验 (>= 0.45 * min(hL, hR))
                const int minH = (std::min)(boxL.height, boxR.height);
                const int maxH = (std::max)(boxL.height, boxR.height);
                const int blockOvY = (std::min)(boxL.y + boxL.height, boxR.y + boxR.height) -
                                     (std::max)(boxL.y, boxR.y);
                if (static_cast<float>(blockOvY) < kMinBlockVerticalOverlapRatio * static_cast<float>(minH)) {
                    continue;
                }

                // 2. 块级水平相邻快速剪枝
                const float maxAllowedGap = (std::max)(
                    kMinBlockGapPrunePx, kMaxBlockGapHeightMultiplier * static_cast<float>(maxH));
                const float blockGap = static_cast<float>(boxR.x - (boxL.x + boxL.width));
                if (blockGap > maxAllowedGap) {
                    continue;
                }

                const auto& charsL = states[idxL].chars;
                const auto& charsR = states[idxR].chars;
                const auto& cboxesL = blocks[idxL].charBoxes;
                const auto& cboxesR = blocks[idxR].charBoxes;

                // 定位左块有效末尾（跳过尾随空白）与右块有效开头（跳过前导空白）
                size_t effEndL = charsL.size();
                while (effEndL > 0 && isSpaceCodepoint(charsL[effEndL - 1].codepoint)) {
                    --effEndL;
                }
                size_t effStartR = 0;
                while (effStartR < charsR.size() && isSpaceCodepoint(charsR[effStartR].codepoint)) {
                    ++effStartR;
                }
                if (effEndL == 0 || effStartR >= charsR.size()) {
                    continue;
                }
                const size_t effLenR = charsR.size() - effStartR;
                const size_t maxK = (std::min)(kMaxBoundaryChars, (std::min)(effEndL, effLenR));

                // 3. 按 k = 3 -> 2 -> 1 优先匹配最长连续边界重复字，校验文本一致 + 原图 charBox 空间重叠
                size_t matchedK = 0;
                for (size_t k = maxK; k >= 1; --k) {
                    const size_t startL = effEndL - k;
                    bool allMatch = true;
                    bool hasNonSpace = false;
                    for (size_t t = 0; t < k; ++t) {
                        const auto& cL = charsL[startL + t];
                        const auto& cR = charsR[effStartR + t];
                        if (cL.codepoint != cR.codepoint || cL.bytes != cR.bytes) {
                            allMatch = false;
                            break;
                        }
                        if (isSpaceCodepoint(cL.codepoint)) {
                            continue;
                        }
                        hasNonSpace = true;
                        if (!areCharBoxesSpatiallyOverlapping(cboxesL[startL + t], cboxesR[effStartR + t])) {
                            allMatch = false;
                            break;
                        }
                    }
                    if (allMatch && hasNonSpace) {
                        matchedK = k;
                        break;
                    }
                }

                if (matchedK == 0) continue;

                // 4. 决策剥离哪一侧：优先保留非孤立侵入侧（紧贴/同文字系统连续）、高置信度、更长正文词组
                const size_t startL = effEndL - matchedK;
                const bool stripRight = decideStripRightSide(
                    charsL, cboxesL, startL, effEndL, blocks[idxL].confidence,
                    charsR, cboxesR, effStartR, matchedK, blocks[idxR].confidence,
                    static_cast<float>(minH));

                if (stripRight) {
                    // 剥离右块前导空白 + matchedK 个重复字 + 剥离后暴露的孤立前导空白
                    const size_t eraseCount = effStartR + matchedK;
                    states[idxR].chars.erase(
                        states[idxR].chars.begin(),
                        states[idxR].chars.begin() + static_cast<std::ptrdiff_t>(eraseCount));
                    blocks[idxR].charBoxes.erase(
                        blocks[idxR].charBoxes.begin(),
                        blocks[idxR].charBoxes.begin() + static_cast<std::ptrdiff_t>(eraseCount));
                    trimLeadingSpaces(idxR);
                    syncBlockFromState(idxR);
                } else {
                    // 剥离左块尾部空白 + matchedK 个重复字 + 剥离后暴露的孤立尾随空白
                    states[idxL].chars.erase(
                        states[idxL].chars.begin() + static_cast<std::ptrdiff_t>(startL),
                        states[idxL].chars.end());
                    blocks[idxL].charBoxes.erase(
                        blocks[idxL].charBoxes.begin() + static_cast<std::ptrdiff_t>(startL),
                        blocks[idxL].charBoxes.end());
                    trimTrailingSpaces(idxL);
                    syncBlockFromState(idxL);
                }
                ++dedupCount;
            }
        }

        if (dedupCount > 0) {
            std::vector<BlockT> compacted;
            compacted.reserve(blocks.size());
            for (size_t i = 0; i < blocks.size(); ++i) {
                if (!states[i].removed && !textOf(blocks[i]).empty()) {
                    compacted.push_back(std::move(blocks[i]));
                }
            }
            blocks = std::move(compacted);
        }
        return dedupCount;
    }

    /// 便捷重载：无需额外回调的块集合（如 OcrResult）直接就地去重
    template <typename BlockT>
    static size_t deduplicateBlocks(std::vector<BlockT>& blocks) {
        return deduplicateBlocks(blocks, [](BlockT&) {});
    }

private:
    static bool decideStripRightSide(const std::vector<Utf8Char>& charsL,
                                     const std::vector<cv::Rect>& cboxesL,
                                     size_t dupStartL,
                                     size_t effEndL,
                                     float confL,
                                     const std::vector<Utf8Char>& charsR,
                                     const std::vector<cv::Rect>& cboxesR,
                                     size_t effStartR,
                                     size_t matchedK,
                                     float confR,
                                     float minH) noexcept {
        // 统计两侧有效非空字符总数（排除纯首尾空白）
        size_t effLenR = charsR.size();
        while (effLenR > effStartR && isSpaceCodepoint(charsR[effLenR - 1].codepoint)) {
            --effLenR;
        }
        const size_t bodyLenL = effEndL;
        const size_t bodyLenR = (effLenR > effStartR) ? (effLenR - effStartR) : 0;

        // 1. 若某侧完全仅包含这 matchedK 个重复字，优先清理被吞并的冗余短碎片块
        const bool leftOnlyDup = (dupStartL == 0);
        const bool rightOnlyDup = (effStartR + matchedK >= effLenR);
        if (leftOnlyDup && !rightOnlyDup) return false;
        if (rightOnlyDup && !leftOnlyDup) return true;
        if (leftOnlyDup && rightOnlyDup) {
            return !(confR > confL + 0.01f);
        }

        // 2. 空白隔离信号：重复段与一侧主体间有空格、而与另一侧紧贴时，剥离隔空格的孤立侵入侧
        const bool leftSpaceBefore = isSpaceCodepoint(charsL[dupStartL - 1].codepoint);
        const bool rightSpaceAfter = isSpaceCodepoint(charsR[effStartR + matchedK].codepoint);
        if (!leftSpaceBefore && rightSpaceAfter) return true;
        if (leftSpaceBefore && !rightSpaceAfter) return false;

        // 3. 文字系统连续性信号（如「好的弹出尺寸」+「寸bug」：尺-寸同 CJK，寸-b 跨语种，果断剥离右块「寸」）
        size_t prevNonSpaceL = dupStartL;
        while (prevNonSpaceL > 0 && isSpaceCodepoint(charsL[prevNonSpaceL - 1].codepoint)) {
            --prevNonSpaceL;
        }
        size_t nextNonSpaceR = effStartR + matchedK;
        while (nextNonSpaceR < effLenR && isSpaceCodepoint(charsR[nextNonSpaceR].codepoint)) {
            ++nextNonSpaceR;
        }
        const bool hasInnerL = (prevNonSpaceL > 0);
        const bool hasInnerR = (nextNonSpaceR < effLenR);
        const uint32_t dupFirstCp = charsL[dupStartL].codepoint;
        const uint32_t dupLastCp = charsL[dupStartL + matchedK - 1].codepoint;

        const bool leftScriptContinuous =
            hasInnerL && sameWordScript(charsL[prevNonSpaceL - 1].codepoint, dupFirstCp);
        const bool rightScriptContinuous =
            hasInnerR && sameWordScript(dupLastCp, charsR[nextNonSpaceR].codepoint);
        if (leftScriptContinuous && !rightScriptContinuous) return true;
        if (!leftScriptContinuous && rightScriptContinuous) return false;

        // 4. 视觉几何紧贴度信号：重复字与哪一侧内部相邻字间隙更紧贴即归属哪一侧
        if (hasInnerL && hasInnerR) {
            const cv::Rect& innerL = cboxesL[prevNonSpaceL - 1];
            const cv::Rect& dupFirstBoxL = cboxesL[dupStartL];
            const cv::Rect& dupLastBoxR = cboxesR[effStartR + matchedK - 1];
            const cv::Rect& innerR = cboxesR[nextNonSpaceR];

            const float gapL = (std::max)(0.0f, static_cast<float>(dupFirstBoxL.x - (innerL.x + innerL.width)));
            const float gapR = (std::max)(0.0f, static_cast<float>(innerR.x - (dupLastBoxR.x + dupLastBoxR.width)));
            const float gapThresh = (std::max)(kInnerGapAdvantageMinPx, kInnerGapAdvantageHeightRatio * minH);
            if (gapL + gapThresh < gapR) return true;
            if (gapR + gapThresh < gapL) return false;
        }

        // 5. 识别置信度显著优势优先
        if (confL > confR + kConfidenceAdvantageEpsilon) return true;
        if (confR > confL + kConfidenceAdvantageEpsilon) return false;

        // 6. 更长正文词组优先
        if (bodyLenL > bodyLenR) return true;
        if (bodyLenR > bodyLenL) return false;

        // 7. 默认保留左侧正文块、剥离右侧框侵入首字
        return true;
    }
};

} // namespace tools3000::ocr

#endif // TOOLS3000_OCR_OCRCROSSBLOCKDEDUPPOLICY_H
