#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// InstalledAppPinyin.h — UWP / 桌面应用名汉字全拼、多音字与音节切片构建器
// ─────────────────────────────────────────────────────────────────────────────

#include "common/UnicodePinyinData.h"
#include "core/utils/WinUtils.h"
#include "search/SearchTextMatcher.h"

#include <algorithm>
#include <array>
#include <cstdint>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::search::app_pinyin {

struct HanziSyllablePair {
    wchar_t ch;
    const char* syllable;
};

/// 常见桌面/UWP 应用汉字精确全拼覆写表：
/// 补充 UnicodePinyinData 中二级汉字（如 哔/浏）并校正少数 GB2312 边界字（如 相/历/理/里/播/接/云/输/知/支/蓝/真/监/家/德/笺/芬）。
inline const char* lookupHanziPrimaryPinyin(wchar_t wch) noexcept {
    if (wch < 0x4E00 || wch > 0x9FFF) {
        return nullptr;
    }
    static constexpr std::array<HanziSyllablePair, 44> kOverrides = {{
        {L'相', "xiang"}, {L'历', "li"},    {L'理', "li"},    {L'里', "li"},
        {L'播', "bo"},    {L'接', "jie"},   {L'家', "jia"},   {L'云', "yun"},
        {L'输', "shu"},   {L'德', "de"},    {L'支', "zhi"},   {L'笺', "jian"},
        {L'蓝', "lan"},   {L'真', "zhen"},  {L'监', "jian"},  {L'知', "zhi"},
        {L'芬', "fen"},   {L'浏', "liu"},   {L'哔', "bi"},    {L'哩', "li"},
        {L'啰', "luo"},   {L'喵', "miao"},  {L'咔', "ka"},    {L'哒', "da"},
        {L'咚', "dong"},  {L'呗', "bei"},   {L'兮', "xi"},    {L'沐', "mu"},
        {L'炫', "xuan"},  {L'睿', "rui"},   {L'麒', "qi"},    {L'麟', "lin"},
        {L'鲲', "kun"},   {L'鹏', "peng"},  {L'鸿', "hong"},  {L'蒙', "meng"},
        {L'讯', "xun"},   {L'钉', "ding"},  {L'掘', "jue"},   {L'酷', "ku"},
        {L'狗', "gou"},   {L'搜', "sou"},   {L'夸', "kua"},   {L'克', "ke"}
    }};
    for (const auto& item : kOverrides) {
        if (item.ch == wch) {
            return item.syllable;
        }
    }

    const uint16_t u = static_cast<uint16_t>(wch);
    if (kUnicodePinyinTableSize == 0 ||
        u < kUnicodePinyinTable[0].unicode ||
        u > kUnicodePinyinTable[kUnicodePinyinTableSize - 1].unicode) {
        return nullptr;
    }
    size_t left = 0;
    size_t right = kUnicodePinyinTableSize - 1;
    while (left <= right) {
        const size_t mid = left + (right - left) / 2;
        const uint16_t midCode = kUnicodePinyinTable[mid].unicode;
        if (midCode == u) {
            return kPinyinSyllables[kUnicodePinyinTable[mid].syllableId];
        }
        if (midCode < u) {
            left = mid + 1;
        } else {
            if (mid == 0) break;
            right = mid - 1;
        }
    }
    return nullptr;
}

/// 常见应用名多音字副读音表（用于生成受限多音全拼与简拼变体，如 音乐->yue/le、银行->xing/hang、重置->zhong/chong）
inline const char* lookupHanziAltPinyin(wchar_t wch) noexcept {
    if (wch < 0x4E00 || wch > 0x9FFF) {
        return nullptr;
    }
    static constexpr std::array<HanziSyllablePair, 21> kPolyphones = {{
        {L'乐', "le"},    {L'行', "hang"},  {L'重', "chong"}, {L'调', "tiao"},
        {L'长', "zhang"}, {L'藏', "zang"},  {L'便', "pian"},  {L'传', "zhuan"},
        {L'校', "jiao"},  {L'数', "shuo"},  {L'会', "kuai"},  {L'单', "shan"},
        {L'解', "xie"},   {L'查', "zha"},   {L'着', "zhuo"},  {L'弹', "dan"},
        {L'觉', "jiao"},  {L'屏', "bing"},  {L'和', "huo"},   {L'卡', "qia"},
        {L'朝', "chao"}
    }};
    for (const auto& item : kPolyphones) {
        if (item.ch == wch) {
            return item.syllable;
        }
    }
    return nullptr;
}

struct PinyinBuildComponents {
    bool hasHanzi = false;
    std::string fullLower;
    std::string acronymLower;
    std::vector<std::string> syllablesLower;
    std::vector<std::string> altFullLowers;
    std::vector<std::string> altAcronymsLower;
};

inline PinyinBuildComponents buildPinyinComponents(std::string_view utf8Name) {
    PinyinBuildComponents out;
    if (utf8Name.empty()) {
        return out;
    }
    const std::wstring wide = tools3000::core::WinUtils::utf8ToWstring(std::string(utf8Name));
    out.syllablesLower.reserve(8);

    enum class CharKind : uint8_t { None, Upper, Lower, Digit };
    std::string cur;
    CharKind prevKind = CharKind::None;

    struct TokenSlot {
        std::string primary;
        std::string alt;
    };
    std::vector<TokenSlot> slots;
    slots.reserve(12);

    auto flushCur = [&]() {
        if (!cur.empty()) {
            slots.push_back(TokenSlot{cur, {}});
            if (out.syllablesLower.size() < text_match::kMaxBoundaryWords) {
                out.syllablesLower.push_back(cur);
            }
        }
        cur.clear();
        prevKind = CharKind::None;
    };

    auto nextSignificantCharKind = [&](size_t fromIdx) noexcept -> CharKind {
        for (size_t k = fromIdx; k < wide.size(); ++k) {
            const wchar_t c = wide[k];
            if (text_match::isCombiningDiacritic(c)) continue;
            char tmp[2]{};
            bool up = false;
            if (text_match::foldLatinCharToAscii(c, tmp, up) > 0) {
                return up ? CharKind::Upper : CharKind::Lower;
            }
            if (c >= L'0' && c <= L'9') return CharKind::Digit;
            return CharKind::None;
        }
        return CharKind::None;
    };

    for (size_t i = 0; i < wide.size(); ++i) {
        const wchar_t ch = wide[i];
        if (text_match::isCombiningDiacritic(ch)) {
            continue;
        }

        char folded[2]{};
        bool isUpper = false;
        const size_t foldedLen = text_match::foldLatinCharToAscii(ch, folded, isUpper);
        if (foldedLen > 0) {
            if (isUpper) {
                const CharKind nextKind = nextSignificantCharKind(i + 1);
                if (!cur.empty() &&
                    (prevKind == CharKind::Lower || prevKind == CharKind::Digit ||
                     (prevKind == CharKind::Upper && nextKind == CharKind::Lower))) {
                    flushCur();
                }
                cur.append(folded, foldedLen);
                prevKind = CharKind::Upper;
            } else {
                if (!cur.empty() && prevKind == CharKind::Digit) {
                    flushCur();
                }
                cur.append(folded, foldedLen);
                prevKind = CharKind::Lower;
            }
        } else if (ch >= L'0' && ch <= L'9') {
            if (!cur.empty() && (prevKind == CharKind::Upper || prevKind == CharKind::Lower)) {
                flushCur();
            }
            cur.push_back(static_cast<char>(ch));
            prevKind = CharKind::Digit;
        } else if (ch >= 0x4E00 && ch <= 0x9FFF) {
            flushCur();
            out.hasHanzi = true;
            const char* primary = lookupHanziPrimaryPinyin(ch);
            std::string primaryStr;
            if (primary && primary[0] != '\0') {
                primaryStr = primary;
            } else {
                const char init = text_match::hanziPinyinInitial(ch);
                if (init != '\0') {
                    primaryStr.assign(1, init);
                }
            }
            if (!primaryStr.empty()) {
                const char* alt = lookupHanziAltPinyin(ch);
                std::string altStr;
                if (alt && alt[0] != '\0' && primaryStr != alt) {
                    altStr = alt;
                }
                if (out.syllablesLower.size() < text_match::kMaxBoundaryWords) {
                    out.syllablesLower.push_back(primaryStr);
                }
                slots.push_back(TokenSlot{std::move(primaryStr), std::move(altStr)});
            }
        } else {
            flushCur();
        }
    }
    flushCur();

    out.fullLower.reserve(slots.size() * 4);
    out.acronymLower.reserve(slots.size());
    std::vector<size_t> polyIndices;
    for (size_t idx = 0; idx < slots.size(); ++idx) {
        out.fullLower += slots[idx].primary;
        if (!slots[idx].primary.empty()) {
            out.acronymLower.push_back(slots[idx].primary.front());
        }
        if (!slots[idx].alt.empty() && polyIndices.size() < 2u) {
            polyIndices.push_back(idx);
        }
    }

    // 仅展开前 2 个多音字（最多 3 个备选变体），避免长名称组合爆炸
    if (!polyIndices.empty()) {
        const size_t maskCount = static_cast<size_t>(1u) << polyIndices.size();
        for (size_t mask = 1u; mask < maskCount; ++mask) {
            std::string altFull;
            std::string altAcronym;
            altFull.reserve(out.fullLower.size() + 4);
            altAcronym.reserve(slots.size());
            for (size_t idx = 0; idx < slots.size(); ++idx) {
                bool useAlt = false;
                for (size_t bit = 0; bit < polyIndices.size(); ++bit) {
                    if (polyIndices[bit] == idx && ((mask & (static_cast<size_t>(1u) << bit)) != 0u)) {
                        useAlt = true;
                        break;
                    }
                }
                const std::string& chosen = useAlt ? slots[idx].alt : slots[idx].primary;
                altFull += chosen;
                if (!chosen.empty()) {
                    altAcronym.push_back(chosen.front());
                }
            }
            if (!altFull.empty() && altFull != out.fullLower &&
                std::find(out.altFullLowers.begin(), out.altFullLowers.end(), altFull) == out.altFullLowers.end()) {
                out.altFullLowers.push_back(std::move(altFull));
            }
            if (!altAcronym.empty() && altAcronym != out.acronymLower &&
                std::find(out.altAcronymsLower.begin(), out.altAcronymsLower.end(), altAcronym) ==
                    out.altAcronymsLower.end()) {
                out.altAcronymsLower.push_back(std::move(altAcronym));
            }
        }
    }

    return out;
}

}  // namespace tools3000::search::app_pinyin
