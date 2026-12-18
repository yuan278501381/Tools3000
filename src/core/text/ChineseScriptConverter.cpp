// ─────────────────────────────────────────────────────────────────────────────
// ChineseScriptConverter.cpp — 离线 OpenCC 中文简繁互转核心引擎实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/text/ChineseScriptConverter.h"

#include "core/logger/Logger.h"
#include "core/utils/WinUtils.h"

#include <windows.h>
#include <zlib.h>

#include <algorithm>
#include <array>
#include <cstdint>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <mutex>
#include <unordered_map>
#include <vector>

namespace tools3000::core::text {
namespace {

constexpr char kPackMagic[4] = {'T', '3', 'O', 'C'};
constexpr uint32_t kPackVersion = 1;
constexpr size_t kTableCount = 15;
constexpr uint32_t kMaxUncompressedBytes = 32u * 1024u * 1024u;

enum TableId : uint8_t {
    kCjkCompat = 0,
    kSTPhrases = 1,
    kSTCharacters = 2,
    kTSPhrases = 3,
    kTSCharacters = 4,
    kTWVariants = 5,
    kTWVariantsPhrases = 6,
    kTWVariantsRev = 7,
    kTWVariantsRevPhrases = 8,
    kTWPhrases = 9,
    kTWPhrasesRev = 10,
    kHKVariants = 11,
    kHKVariantsPhrases = 12,
    kHKVariantsRev = 13,
    kHKVariantsRevPhrases = 14,
};

struct DictEntry {
    uint32_t keyOffset = 0;
    uint16_t keyLen = 0;
    uint32_t valOffset = 0;
    uint16_t valLen = 0;
};

struct DictTable {
    std::vector<char32_t> pool;
    std::unordered_map<char32_t, std::vector<DictEntry>> buckets;
    uint16_t maxKeyLen = 0;

    bool empty() const noexcept { return buckets.empty(); }

    const DictEntry* matchLongestAt(const std::u32string& text, size_t pos) const noexcept {
        if (pos >= text.size() || buckets.empty()) {
            return nullptr;
        }
        auto it = buckets.find(text[pos]);
        if (it == buckets.end()) {
            return nullptr;
        }
        const size_t remaining = text.size() - pos;
        for (const auto& entry : it->second) {
            if (entry.keyLen > remaining) {
                continue;
            }
            if (entry.keyLen == 1) {
                return &entry;
            }
            if (std::memcmp(text.data() + pos, pool.data() + entry.keyOffset,
                            static_cast<size_t>(entry.keyLen) * sizeof(char32_t)) == 0) {
                return &entry;
            }
        }
        return nullptr;
    }
};

struct OpenCcPack {
    bool loaded = false;
    std::array<DictTable, kTableCount> tables;
};

uint16_t readU16Le(const uint8_t* p) noexcept {
    return static_cast<uint16_t>(p[0]) | (static_cast<uint16_t>(p[1]) << 8);
}

uint32_t readU32Le(const uint8_t* p) noexcept {
    return static_cast<uint32_t>(p[0])
         | (static_cast<uint32_t>(p[1]) << 8)
         | (static_cast<uint32_t>(p[2]) << 16)
         | (static_cast<uint32_t>(p[3]) << 24);
}

void decodeUtf8ToU32(const uint8_t* data, size_t len, std::vector<char32_t>& out) {
    size_t i = 0;
    while (i < len) {
        const uint8_t c = data[i];
        char32_t cp = 0xFFFD;
        if (c < 0x80) {
            cp = c;
            i += 1;
        } else if ((c & 0xE0) == 0xC0 && i + 1 < len) {
            cp = ((static_cast<char32_t>(c & 0x1F) << 6) |
                  static_cast<char32_t>(data[i + 1] & 0x3F));
            i += 2;
        } else if ((c & 0xF0) == 0xE0 && i + 2 < len) {
            cp = ((static_cast<char32_t>(c & 0x0F) << 12) |
                  (static_cast<char32_t>(data[i + 1] & 0x3F) << 6) |
                  static_cast<char32_t>(data[i + 2] & 0x3F));
            i += 3;
        } else if ((c & 0xF8) == 0xF0 && i + 3 < len) {
            cp = ((static_cast<char32_t>(c & 0x07) << 18) |
                  (static_cast<char32_t>(data[i + 1] & 0x3F) << 12) |
                  (static_cast<char32_t>(data[i + 2] & 0x3F) << 6) |
                  static_cast<char32_t>(data[i + 3] & 0x3F));
            i += 4;
        } else {
            i += 1;
        }
        out.push_back(cp);
    }
}

std::u32string wstringToU32(std::wstring_view ws) {
    std::u32string out;
    out.reserve(ws.size());
    for (size_t i = 0; i < ws.size(); ++i) {
        const wchar_t ch = ws[i];
        if (ch >= 0xD800 && ch <= 0xDBFF && i + 1 < ws.size()) {
            const wchar_t low = ws[i + 1];
            if (low >= 0xDC00 && low <= 0xDFFF) {
                const char32_t cp = 0x10000u
                    + ((static_cast<char32_t>(ch - 0xD800) << 10)
                       | static_cast<char32_t>(low - 0xDC00));
                out.push_back(cp);
                ++i;
                continue;
            }
        }
        out.push_back(static_cast<char32_t>(ch));
    }
    return out;
}

std::wstring u32ToWstring(const std::u32string& u32) {
    std::wstring out;
    out.reserve(u32.size());
    for (char32_t cp : u32) {
        if (cp <= 0xFFFFu) {
            out.push_back(static_cast<wchar_t>(cp));
        } else if (cp <= 0x10FFFFu) {
            const char32_t v = cp - 0x10000u;
            out.push_back(static_cast<wchar_t>(0xD800u + (v >> 10)));
            out.push_back(static_cast<wchar_t>(0xDC00u + (v & 0x3FFu)));
        }
    }
    return out;
}

bool isHanCodePoint(char32_t cp) noexcept {
    return (cp >= 0x3400u && cp <= 0x4DBFu)   // CJK Ext A
        || (cp >= 0x4E00u && cp <= 0x9FFFu)   // CJK Unified Ideographs
        || (cp >= 0xF900u && cp <= 0xFAFFu)   // CJK Compatibility Ideographs
        || (cp >= 0x20000u && cp <= 0x2EBF0u) // CJK Ext B..F
        || (cp >= 0x30000u && cp <= 0x323AFu);// CJK Ext G..H
}

std::filesystem::path findPackFilePath() {
    namespace fs = std::filesystem;
    std::error_code ec;
    const fs::path rel = fs::path(L"resources") / L"opencc" / L"t3k_opencc.bin";

    const fs::path exeDir = WinUtils::getExeDirectory();
    if (!exeDir.empty()) {
        fs::path cur = exeDir;
        for (int depth = 0; depth < 5; ++depth) {
            const fs::path candidate = cur / rel;
            if (fs::is_regular_file(candidate, ec) && !ec) {
                return candidate;
            }
            if (!cur.has_parent_path() || cur == cur.parent_path()) {
                break;
            }
            cur = cur.parent_path();
        }
    }

    const fs::path cwd = fs::current_path(ec);
    if (!ec && !cwd.empty()) {
        fs::path cur = cwd;
        for (int depth = 0; depth < 4; ++depth) {
            const fs::path candidate = cur / rel;
            if (fs::is_regular_file(candidate, ec) && !ec) {
                return candidate;
            }
            if (!cur.has_parent_path() || cur == cur.parent_path()) {
                break;
            }
            cur = cur.parent_path();
        }
    }
    return {};
}

bool loadPackFromFile(const std::filesystem::path& packPath, OpenCcPack& pack) {
    std::ifstream ifs(packPath, std::ios::binary | std::ios::ate);
    if (!ifs.is_open()) {
        return false;
    }
    const std::streamoff fileSize = ifs.tellg();
    if (fileSize < 16 || fileSize > static_cast<std::streamoff>(kMaxUncompressedBytes)) {
        return false;
    }
    std::vector<uint8_t> compressed(static_cast<size_t>(fileSize));
    ifs.seekg(0, std::ios::beg);
    if (!ifs.read(reinterpret_cast<char*>(compressed.data()), fileSize)) {
        return false;
    }

    if (std::memcmp(compressed.data(), kPackMagic, 4) != 0) {
        return false;
    }
    const uint32_t version = readU32Le(compressed.data() + 4);
    const uint32_t rawSize = readU32Le(compressed.data() + 8);
    if (version != kPackVersion || rawSize < 2 || rawSize > kMaxUncompressedBytes) {
        return false;
    }

    std::vector<uint8_t> raw(rawSize);
    uLongf destLen = static_cast<uLongf>(rawSize);
    const int zrc = uncompress(
        raw.data(), &destLen,
        compressed.data() + 12,
        static_cast<uLong>(compressed.size() - 12));
    if (zrc != Z_OK || destLen != rawSize) {
        return false;
    }

    size_t pos = 0;
    if (pos + 2 > raw.size()) {
        return false;
    }
    const uint16_t tableCount = readU16Le(raw.data() + pos);
    pos += 2;

    std::vector<char32_t> tmpKey;
    std::vector<char32_t> tmpVal;
    for (uint16_t t = 0; t < tableCount; ++t) {
        if (pos + 5 > raw.size()) {
            return false;
        }
        const uint8_t tableId = raw[pos];
        const uint32_t entryCount = readU32Le(raw.data() + pos + 1);
        pos += 5;

        DictTable* dst = (tableId < kTableCount) ? &pack.tables[tableId] : nullptr;
        if (dst) {
            dst->pool.reserve(static_cast<size_t>(entryCount) * 4);
        }

        for (uint32_t e = 0; e < entryCount; ++e) {
            if (pos + 4 > raw.size()) {
                return false;
            }
            const uint16_t kLenBytes = readU16Le(raw.data() + pos);
            const uint16_t vLenBytes = readU16Le(raw.data() + pos + 2);
            pos += 4;
            if (pos + kLenBytes + vLenBytes > raw.size()) {
                return false;
            }
            if (dst && kLenBytes > 0) {
                tmpKey.clear();
                tmpVal.clear();
                decodeUtf8ToU32(raw.data() + pos, kLenBytes, tmpKey);
                decodeUtf8ToU32(raw.data() + pos + kLenBytes, vLenBytes, tmpVal);
                if (!tmpKey.empty() && tmpKey.size() <= 0xFFFFu && tmpVal.size() <= 0xFFFFu) {
                    DictEntry entry;
                    entry.keyOffset = static_cast<uint32_t>(dst->pool.size());
                    entry.keyLen = static_cast<uint16_t>(tmpKey.size());
                    dst->pool.insert(dst->pool.end(), tmpKey.begin(), tmpKey.end());
                    entry.valOffset = static_cast<uint32_t>(dst->pool.size());
                    entry.valLen = static_cast<uint16_t>(tmpVal.size());
                    dst->pool.insert(dst->pool.end(), tmpVal.begin(), tmpVal.end());
                    dst->buckets[tmpKey[0]].push_back(entry);
                    if (entry.keyLen > dst->maxKeyLen) {
                        dst->maxKeyLen = entry.keyLen;
                    }
                }
            }
            pos += kLenBytes + vLenBytes;
        }

        if (dst) {
            for (auto& kv : dst->buckets) {
                std::stable_sort(kv.second.begin(), kv.second.end(),
                                 [](const DictEntry& a, const DictEntry& b) {
                                     return a.keyLen > b.keyLen;
                                 });
            }
        }
    }

    pack.loaded = !pack.tables[kSTCharacters].empty() && !pack.tables[kTSCharacters].empty();
    return pack.loaded;
}

const OpenCcPack& getPack() {
    static std::once_flag initFlag;
    static OpenCcPack pack;
    std::call_once(initFlag, []() {
        const auto packPath = findPackFilePath();
        if (packPath.empty()) {
            LOG_WARN("[OpenCC] Dictionary pack resources/opencc/t3k_opencc.bin not found; falling back to LCMapStringEx");
            return;
        }
        if (!loadPackFromFile(packPath, pack)) {
            LOG_WARN("[OpenCC] Failed to load dictionary pack {}; falling back to LCMapStringEx",
                     WinUtils::pathToUtf8(packPath));
            pack = OpenCcPack{};
            return;
        }
        LOG_INFO("[OpenCC] Loaded offline dictionary pack from {}", WinUtils::pathToUtf8(packPath));
    });
    return pack;
}

std::u32string applyStage(const std::u32string& input,
                          const OpenCcPack& pack,
                          const TableId* tableIds,
                          size_t tableCount) {
    std::u32string out;
    out.reserve(input.size());
    size_t pos = 0;
    while (pos < input.size()) {
        const DictTable* bestTable = nullptr;
        const DictEntry* bestEntry = nullptr;
        for (size_t i = 0; i < tableCount; ++i) {
            const DictTable& table = pack.tables[tableIds[i]];
            const DictEntry* hit = table.matchLongestAt(input, pos);
            if (hit && (!bestEntry || hit->keyLen > bestEntry->keyLen)) {
                bestTable = &table;
                bestEntry = hit;
            }
        }
        if (bestEntry && bestTable) {
            out.append(bestTable->pool.data() + bestEntry->valOffset, bestEntry->valLen);
            pos += bestEntry->keyLen;
        } else {
            out.push_back(input[pos]);
            pos += 1;
        }
    }
    return out;
}

std::u32string runOpenCcPipeline(const std::u32string& input,
                                 const OpenCcPack& pack,
                                 bool toTraditional,
                                 ChineseConvertProfile profile) {
    // Stage 0: CJK 兼容表意文字规范化（与 OpenCC 官方 normalization 保持一致）
    static constexpr TableId kNormStage[] = {kCjkCompat};
    std::u32string cur = applyStage(input, pack, kNormStage, 1);

    if (toTraditional) {
        static constexpr TableId kS2TStage[] = {kSTPhrases, kSTCharacters};
        cur = applyStage(cur, pack, kS2TStage, 2);

        if (profile == ChineseConvertProfile::Taiwan) {
            static constexpr TableId kTwVarStage[] = {kTWVariantsPhrases, kTWVariants};
            cur = applyStage(cur, pack, kTwVarStage, 2);
        } else if (profile == ChineseConvertProfile::TaiwanPhrases) {
            static constexpr TableId kTwPhraseStage[] = {kTWPhrases, kTWVariantsPhrases, kTWVariants};
            cur = applyStage(cur, pack, kTwPhraseStage, 3);
        } else if (profile == ChineseConvertProfile::HongKong) {
            static constexpr TableId kHkVarStage[] = {kHKVariantsPhrases, kHKVariants};
            cur = applyStage(cur, pack, kHkVarStage, 2);
        }
    } else {
        if (profile == ChineseConvertProfile::Taiwan) {
            static constexpr TableId kTwRevStage[] = {kTWVariantsRevPhrases, kTWVariantsRev};
            cur = applyStage(cur, pack, kTwRevStage, 2);
        } else if (profile == ChineseConvertProfile::TaiwanPhrases) {
            static constexpr TableId kTwRevPhraseStage[] = {
                kTWPhrasesRev, kTWVariantsRevPhrases, kTWVariantsRev};
            cur = applyStage(cur, pack, kTwRevPhraseStage, 3);
        } else if (profile == ChineseConvertProfile::HongKong) {
            static constexpr TableId kHkRevStage[] = {kHKVariantsRevPhrases, kHKVariantsRev};
            cur = applyStage(cur, pack, kHkRevStage, 2);
        }

        static constexpr TableId kT2SStage[] = {kTSPhrases, kTSCharacters};
        cur = applyStage(cur, pack, kT2SStage, 2);
    }
    return cur;
}

std::wstring fallbackLcMap(std::wstring_view input, bool toTraditional) {
    if (input.empty()) {
        return {};
    }
    const DWORD flags = toTraditional ? LCMAP_TRADITIONAL_CHINESE : LCMAP_SIMPLIFIED_CHINESE;
    const int srcLen = static_cast<int>(input.size());
    const int needed = LCMapStringEx(
        LOCALE_NAME_INVARIANT, flags,
        input.data(), srcLen, nullptr, 0,
        nullptr, nullptr, 0);
    if (needed <= 0) {
        return std::wstring(input);
    }
    std::wstring out(static_cast<size_t>(needed), L'\0');
    const int written = LCMapStringEx(
        LOCALE_NAME_INVARIANT, flags,
        input.data(), srcLen, out.data(), needed,
        nullptr, nullptr, 0);
    if (written <= 0) {
        return std::wstring(input);
    }
    out.resize(static_cast<size_t>(written));
    return out;
}

size_t countCodePointDiffs(const std::u32string& a, const std::u32string& b) noexcept {
    const size_t minLen = std::min(a.size(), b.size());
    size_t diffs = (a.size() > b.size()) ? (a.size() - b.size()) : (b.size() - a.size());
    for (size_t i = 0; i < minLen; ++i) {
        if (a[i] != b[i]) {
            ++diffs;
        }
    }
    return diffs;
}

/// 在字形得分精确持平时，按首个出现差异的字形决定自动方向（确保确定性且符合阅读直觉）
bool firstDistinctCharPrefersTraditional(const std::u32string& src,
                                         const std::u32string& toTrad,
                                         const std::u32string& toSimp) noexcept {
    const size_t n = std::min({src.size(), toTrad.size(), toSimp.size()});
    for (size_t i = 0; i < n; ++i) {
        const bool tradChanged = (toTrad[i] != src[i]);
        const bool simpChanged = (toSimp[i] != src[i]);
        if (tradChanged != simpChanged) {
            return tradChanged;
        }
    }
    return true;
}

std::string toLowerAscii(std::string_view sv) {
    std::string s(sv);
    for (char& c : s) {
        if (c >= 'A' && c <= 'Z') {
            c = static_cast<char>(c - 'A' + 'a');
        }
    }
    return s;
}

} // namespace

bool ChineseScriptConverter::containsHanCharacters(std::wstring_view input) noexcept {
    for (size_t i = 0; i < input.size(); ++i) {
        char32_t cp = static_cast<char32_t>(input[i]);
        if (cp >= 0xD800u && cp <= 0xDBFFu && i + 1 < input.size()) {
            const char32_t low = static_cast<char32_t>(input[i + 1]);
            if (low >= 0xDC00u && low <= 0xDFFFu) {
                cp = 0x10000u + (((cp - 0xD800u) << 10) | (low - 0xDC00u));
                ++i;
            }
        }
        if (isHanCodePoint(cp)) {
            return true;
        }
    }
    return false;
}

bool ChineseScriptConverter::isDictionaryLoaded() {
    return getPack().loaded;
}

ChineseScriptKind ChineseScriptConverter::detectScript(
    std::wstring_view input,
    ChineseConvertProfile profile) {
    if (input.empty() || !containsHanCharacters(input)) {
        return ChineseScriptKind::Unknown;
    }

    const auto& pack = getPack();
    const std::u32string src = wstringToU32(input);
    std::u32string toTrad;
    std::u32string toSimp;
    if (pack.loaded) {
        toTrad = runOpenCcPipeline(src, pack, true, profile);
        toSimp = runOpenCcPipeline(src, pack, false, profile);
    } else {
        toTrad = wstringToU32(fallbackLcMap(input, true));
        toSimp = wstringToU32(fallbackLcMap(input, false));
    }

    const size_t diffToTrad = countCodePointDiffs(src, toTrad);
    const size_t diffToSimp = countCodePointDiffs(src, toSimp);
    if (diffToTrad == 0 && diffToSimp == 0) {
        return ChineseScriptKind::Unknown;
    }
    if (diffToTrad > diffToSimp) {
        return ChineseScriptKind::Simplified;
    }
    if (diffToSimp > diffToTrad) {
        return ChineseScriptKind::Traditional;
    }
    return ChineseScriptKind::Mixed;
}

ChineseConvertResult ChineseScriptConverter::convert(
    std::wstring_view input,
    ChineseConvertDirection direction,
    ChineseConvertProfile profile) {
    ChineseConvertResult res;
    res.text.assign(input.begin(), input.end());
    if (input.empty()) {
        return res;
    }

    const auto& pack = getPack();
    res.usedOpenCcDictionary = pack.loaded;

    if (!containsHanCharacters(input)) {
        return res;
    }

    const std::u32string src = wstringToU32(input);
    auto runDir = [&](bool toTrad) -> std::u32string {
        if (pack.loaded) {
            return runOpenCcPipeline(src, pack, toTrad, profile);
        }
        return wstringToU32(fallbackLcMap(input, toTrad));
    };

    if (direction == ChineseConvertDirection::Auto) {
        const std::u32string toTrad = runDir(true);
        const std::u32string toSimp = runDir(false);
        const size_t diffToTrad = countCodePointDiffs(src, toTrad);
        const size_t diffToSimp = countCodePointDiffs(src, toSimp);

        if (diffToTrad == 0 && diffToSimp == 0) {
            res.detectedSource = ChineseScriptKind::Unknown;
            res.targetScript = ChineseScriptKind::Unknown;
            return res;
        }

        bool chooseTrad = false;
        if (diffToTrad > diffToSimp) {
            res.detectedSource = ChineseScriptKind::Simplified;
            chooseTrad = true;
        } else if (diffToSimp > diffToTrad) {
            res.detectedSource = ChineseScriptKind::Traditional;
            chooseTrad = false;
        } else {
            res.detectedSource = ChineseScriptKind::Mixed;
            chooseTrad = firstDistinctCharPrefersTraditional(src, toTrad, toSimp);
        }

        const std::u32string& chosen = chooseTrad ? toTrad : toSimp;
        res.targetScript = chooseTrad ? ChineseScriptKind::Traditional
                                      : ChineseScriptKind::Simplified;
        res.changedChars = chooseTrad ? diffToTrad : diffToSimp;
        res.changed = (chosen != src);
        res.text = u32ToWstring(chosen);
        return res;
    }

    const bool toTrad = (direction == ChineseConvertDirection::ToTraditional);
    const std::u32string out = runDir(toTrad);
    res.targetScript = toTrad ? ChineseScriptKind::Traditional
                              : ChineseScriptKind::Simplified;
    res.changedChars = countCodePointDiffs(src, out);
    res.changed = (out != src);
    res.detectedSource = res.changed
        ? (toTrad ? ChineseScriptKind::Simplified : ChineseScriptKind::Traditional)
        : res.targetScript;
    res.text = u32ToWstring(out);
    return res;
}

ChineseConvertResultUtf8 ChineseScriptConverter::convertUtf8(
    std::string_view inputUtf8,
    ChineseConvertDirection direction,
    ChineseConvertProfile profile) {
    const std::wstring wide = WinUtils::utf8ToWstring(std::string(inputUtf8));
    const ChineseConvertResult r = convert(wide, direction, profile);
    ChineseConvertResultUtf8 out;
    out.text = WinUtils::wstringToUtf8(r.text);
    out.detectedSource = r.detectedSource;
    out.targetScript = r.targetScript;
    out.changedChars = r.changedChars;
    out.changed = r.changed;
    out.usedOpenCcDictionary = r.usedOpenCcDictionary;
    return out;
}

ChineseConvertDirection ChineseScriptConverter::parseDirection(std::string_view value) noexcept {
    const std::string lower = toLowerAscii(value);
    if (lower == "to_traditional" || lower == "traditional" || lower == "s2t" || lower == "zh-tw" || lower == "zh-hant") {
        return ChineseConvertDirection::ToTraditional;
    }
    if (lower == "to_simplified" || lower == "simplified" || lower == "t2s" || lower == "zh-cn" || lower == "zh-hans") {
        return ChineseConvertDirection::ToSimplified;
    }
    return ChineseConvertDirection::Auto;
}

std::string ChineseScriptConverter::directionToString(ChineseConvertDirection direction) {
    switch (direction) {
    case ChineseConvertDirection::ToTraditional: return "to_traditional";
    case ChineseConvertDirection::ToSimplified:  return "to_simplified";
    case ChineseConvertDirection::Auto:
    default:                                     return "auto";
    }
}

ChineseConvertProfile ChineseScriptConverter::parseProfile(std::string_view value) noexcept {
    const std::string lower = toLowerAscii(value);
    if (lower == "tw" || lower == "taiwan" || lower == "s2tw") {
        return ChineseConvertProfile::Taiwan;
    }
    if (lower == "tw_phrases" || lower == "twp" || lower == "s2twp") {
        return ChineseConvertProfile::TaiwanPhrases;
    }
    if (lower == "hk" || lower == "hongkong" || lower == "s2hk") {
        return ChineseConvertProfile::HongKong;
    }
    return ChineseConvertProfile::Standard;
}

std::string ChineseScriptConverter::profileToString(ChineseConvertProfile profile) {
    switch (profile) {
    case ChineseConvertProfile::Taiwan:        return "tw";
    case ChineseConvertProfile::TaiwanPhrases: return "tw_phrases";
    case ChineseConvertProfile::HongKong:      return "hk";
    case ChineseConvertProfile::Standard:
    default:                                   return "standard";
    }
}

std::string ChineseScriptConverter::scriptKindToString(ChineseScriptKind kind) {
    switch (kind) {
    case ChineseScriptKind::Simplified:  return "simplified";
    case ChineseScriptKind::Traditional: return "traditional";
    case ChineseScriptKind::Mixed:       return "mixed";
    case ChineseScriptKind::Unknown:
    default:                             return "unknown";
    }
}

} // namespace tools3000::core::text
