#include "core/i18n/UiI18n.h"

#include "core/config/ConfigManager.h"
#include "core/utils/WinUtils.h"

#include <windows.h>
#include <nlohmann/json.hpp>

#include <algorithm>
#include <array>
#include <atomic>
#include <cctype>
#include <cwctype>
#include <deque>
#include <fstream>
#include <map>
#include <memory>
#include <mutex>
#include <shared_mutex>
#include <unordered_map>
#include <vector>

namespace tools3000::core {

namespace {

struct TranslatedEntry {
    std::string utf8;
    std::wstring wide;
};

struct NativeCatalog {
    bool loaded = false;
    std::unordered_map<std::string, TranslatedEntry> entries;
};

struct ActiveCustomSlot {
    bool resolved = false;
    bool hasPack = false;
    bool isExtension = false;
    bool isRtl = false;
    UiLanguage effectiveLang = UiLanguage::EnUS;
    std::string keySetting;
    CustomLanguagePackMeta meta;
    std::filesystem::path packFilePath;
    std::shared_ptr<const NativeCatalog> nativeOverlay;
    bool nativeAttempted = false;
};

struct I18nState {
    std::shared_mutex mutex;
    std::string testOverrideLang;
    bool hasTestOverride = false;
    std::atomic<bool> hasTestOverrideFast{false};
    std::atomic<uint64_t> cachedConfigVersion{0};
    std::atomic<uint64_t> customPackGeneration{1};
    std::atomic<uint64_t> cachedCustomPackGen{0};
    std::atomic<uint8_t> cachedEffectiveLang{static_cast<uint8_t>(UiLanguage::EnUS)};
    std::atomic<bool> cachedHasCustomPack{false};
    std::atomic<bool> cachedEffectiveRtl{false};
    std::filesystem::path testCatalogDir;
    std::filesystem::path testCustomPackDir;
    /// 严格单活跃自定义语言包槽位（不预加载 native，不常驻 ui，切换语种/重载时立即释放旧覆盖层）
    ActiveCustomSlot activeCustom;
    /// 严格单活跃语种按需懒加载槽位：切换语言或加载新语种时立即释放旧词典，避免驻留多份大词典
    std::array<std::shared_ptr<const NativeCatalog>, UiI18n::kSupportedLanguageCount> catalogs;
    /// 轻量级稳定 C 字符串驻留池：仅驻留曾通过 trWCstr/trUtf8Cstr 访问的短语，
    /// 使整张旧 NativeCatalog 可在切换语言时 100% 物理销毁且已返回裸指针永久 0 UAF
    std::deque<std::wstring> cstrWidePool;
    std::unordered_map<std::wstring, const wchar_t*> cstrWideIndex;
    std::deque<std::string> cstrUtf8Pool;
    std::unordered_map<std::string, const char*> cstrUtf8Index;
};

I18nState& state() {
    static I18nState instance;
    return instance;
}

void evictOtherCatalogsLocked(I18nState& st, std::size_t keepIdx) noexcept {
    for (std::size_t i = 0; i < st.catalogs.size(); ++i) {
        if (i != keepIdx) {
            st.catalogs[i].reset();
        }
    }
}

const wchar_t* internWideCstr(const std::wstring& value) {
    auto& st = state();
    {
        std::shared_lock<std::shared_mutex> rlock(st.mutex);
        if (const auto it = st.cstrWideIndex.find(value); it != st.cstrWideIndex.end()) {
            return it->second;
        }
    }
    std::unique_lock<std::shared_mutex> wlock(st.mutex);
    if (const auto it = st.cstrWideIndex.find(value); it != st.cstrWideIndex.end()) {
        return it->second;
    }
    st.cstrWidePool.push_back(value);
    const wchar_t* stablePtr = st.cstrWidePool.back().c_str();
    st.cstrWideIndex.emplace(st.cstrWidePool.back(), stablePtr);
    return stablePtr;
}

const char* internUtf8Cstr(const std::string& value) {
    auto& st = state();
    {
        std::shared_lock<std::shared_mutex> rlock(st.mutex);
        if (const auto it = st.cstrUtf8Index.find(value); it != st.cstrUtf8Index.end()) {
            return it->second;
        }
    }
    std::unique_lock<std::shared_mutex> wlock(st.mutex);
    if (const auto it = st.cstrUtf8Index.find(value); it != st.cstrUtf8Index.end()) {
        return it->second;
    }
    st.cstrUtf8Pool.push_back(value);
    const char* stablePtr = st.cstrUtf8Pool.back().c_str();
    st.cstrUtf8Index.emplace(st.cstrUtf8Pool.back(), stablePtr);
    return stablePtr;
}

std::string toLowerAscii(std::string_view sv) {
    std::string out;
    out.reserve(sv.size());
    for (unsigned char ch : sv) {
        if (ch == '_') {
            out.push_back('-');
        } else {
            out.push_back(static_cast<char>(std::tolower(ch)));
        }
    }
    while (!out.empty() && std::isspace(static_cast<unsigned char>(out.front()))) {
        out.erase(out.begin());
    }
    while (!out.empty() && std::isspace(static_cast<unsigned char>(out.back()))) {
        out.pop_back();
    }
    return out;
}

std::string_view extractPrimarySubtag(std::string_view lowerNormalized) noexcept {
    const std::size_t dash = lowerNormalized.find('-');
    return (dash == std::string_view::npos) ? lowerNormalized : lowerNormalized.substr(0, dash);
}

std::string queryRawSystemLocaleTagImpl() {
    const LANGID langId = GetUserDefaultUILanguage();
    wchar_t localeBuf[LOCALE_NAME_MAX_LENGTH] = {};
    if (LCIDToLocaleName(MAKELCID(langId, SORT_DEFAULT), localeBuf, LOCALE_NAME_MAX_LENGTH, 0) > 0 &&
        localeBuf[0] != L'\0') {
        return WinUtils::wstringToUtf8(localeBuf);
    }
    if (GetUserDefaultLocaleName(localeBuf, LOCALE_NAME_MAX_LENGTH) > 0 && localeBuf[0] != L'\0') {
        return WinUtils::wstringToUtf8(localeBuf);
    }
    return "en-US";
}

std::filesystem::path resolveCatalogFilePath(const char* canonicalTag, const std::filesystem::path& testDir) {
    const std::wstring filename = WinUtils::utf8ToWstring(std::string(canonicalTag) + ".json");
    if (!testDir.empty()) {
        const auto p = testDir / filename;
        std::error_code ec;
        if (std::filesystem::is_regular_file(p, ec)) return p;
        return {};
    }

    const auto exeDir = WinUtils::getExeDirectory();
    const std::array<std::filesystem::path, 5> candidates = {
        exeDir / L"resources" / L"locales" / L"native" / filename,
        exeDir / L"locales" / L"native" / filename,
        exeDir.parent_path() / L"resources" / L"locales" / L"native" / filename,
        exeDir.parent_path().parent_path() / L"resources" / L"locales" / L"native" / filename,
        std::filesystem::current_path() / L"resources" / L"locales" / L"native" / filename,
    };

    for (const auto& candidate : candidates) {
        std::error_code ec;
        if (!candidate.empty() && std::filesystem::is_regular_file(candidate, ec)) {
            return candidate;
        }
    }
    return {};
}

std::shared_ptr<const NativeCatalog> loadCatalogFromDisk(UiLanguage lang, const std::filesystem::path& testDir) {
    if (lang == UiLanguage::ZhCN || lang == UiLanguage::EnUS) {
        return nullptr;
    }
    auto cat = std::make_shared<NativeCatalog>();

    const char* tag = UiI18n::toCanonicalTag(lang);
    const auto filePath = resolveCatalogFilePath(tag, testDir);
    if (filePath.empty()) {
        return cat;
    }

    try {
        std::ifstream ifs(filePath, std::ios::binary);
        if (!ifs.is_open()) {
            return cat;
        }
        const auto parsed = nlohmann::json::parse(ifs, nullptr, true, true);
        if (!parsed.is_object()) {
            return cat;
        }
        cat->entries.reserve(parsed.size());
        for (auto it = parsed.begin(); it != parsed.end(); ++it) {
            if (!it.value().is_string()) continue;
            const std::string key = it.key();
            const std::string val = it.value().get<std::string>();
            if (key.empty() || val.empty()) continue;
            std::wstring wide = WinUtils::utf8ToWstring(val);
            cat->entries.emplace(key, TranslatedEntry{val, std::move(wide)});
        }
        cat->loaded = !cat->entries.empty();
    } catch (...) {
        // 词典异常时优雅降级为英文兜底，绝不阻塞原生 UI 渲染
    }
    return cat;
}

std::shared_ptr<const NativeCatalog> getOrLoadCatalog(UiLanguage lang) {
    // 简体中文与美式英语直接走内联源码字面量，严格零磁盘 I/O 与零词典对象分配
    if (lang == UiLanguage::ZhCN || lang == UiLanguage::EnUS) {
        return nullptr;
    }
    const std::size_t idx = static_cast<std::size_t>(lang);
    auto& st = state();
    if (idx >= st.catalogs.size()) {
        return nullptr;
    }
    {
        std::shared_lock<std::shared_mutex> rlock(st.mutex);
        if (st.catalogs[idx]) {
            return st.catalogs[idx];
        }
    }

    std::filesystem::path testDir;
    {
        std::shared_lock<std::shared_mutex> rlock(st.mutex);
        testDir = st.testCatalogDir;
    }
    auto loaded = loadCatalogFromDisk(lang, testDir);

    std::unique_lock<std::shared_mutex> wlock(st.mutex);
    // 严格单语种常驻：载入新语种词典前立即释放其他非活跃语种的旧词典
    evictOtherCatalogsLocked(st, idx);
    if (!st.catalogs[idx]) {
        st.catalogs[idx] = std::move(loaded);
    }
    return st.catalogs[idx];
}

std::string buildCompositeKey(std::string_view zhUtf8, std::string_view enUtf8) {
    std::string key;
    key.reserve(zhUtf8.size() + 2 + enUtf8.size());
    key.append(zhUtf8);
    key.append("||");
    key.append(enUtf8);
    return key;
}

std::string trimAsciiCopy(std::string_view sv) {
    std::size_t start = 0;
    while (start < sv.size() && std::isspace(static_cast<unsigned char>(sv[start]))) {
        ++start;
    }
    std::size_t end = sv.size();
    while (end > start && std::isspace(static_cast<unsigned char>(sv[end - 1]))) {
        --end;
    }
    return std::string(sv.substr(start, end - start));
}

bool equalsIgnoreCaseAscii(std::wstring_view a, std::wstring_view b) noexcept {
    if (a.size() != b.size()) return false;
    for (std::size_t i = 0; i < a.size(); ++i) {
        if (std::towlower(a[i]) != std::towlower(b[i])) return false;
    }
    return true;
}

bool isValidUtf8(std::string_view sv) noexcept {
    const unsigned char* bytes = reinterpret_cast<const unsigned char*>(sv.data());
    const std::size_t n = sv.size();
    std::size_t i = 0;
    while (i < n) {
        const unsigned char c = bytes[i];
        if (c <= 0x7Fu) {
            ++i;
            continue;
        }
        if (c >= 0xC2u && c <= 0xDFu) {
            if (i + 1 >= n || (bytes[i + 1] & 0xC0u) != 0x80u) return false;
            i += 2;
            continue;
        }
        if (c >= 0xE0u && c <= 0xEFu) {
            if (i + 2 >= n) return false;
            const unsigned char c1 = bytes[i + 1];
            const unsigned char c2 = bytes[i + 2];
            if ((c1 & 0xC0u) != 0x80u || (c2 & 0xC0u) != 0x80u) return false;
            if (c == 0xE0u && c1 < 0xA0u) return false; // overlong
            if (c == 0xEDu && c1 >= 0xA0u) return false; // UTF-16 surrogate
            i += 3;
            continue;
        }
        if (c >= 0xF0u && c <= 0xF4u) {
            if (i + 3 >= n) return false;
            const unsigned char c1 = bytes[i + 1];
            const unsigned char c2 = bytes[i + 2];
            const unsigned char c3 = bytes[i + 3];
            if ((c1 & 0xC0u) != 0x80u || (c2 & 0xC0u) != 0x80u || (c3 & 0xC0u) != 0x80u) return false;
            if (c == 0xF0u && c1 < 0x90u) return false; // overlong
            if (c == 0xF4u && c1 >= 0x90u) return false; // > U+10FFFF
            i += 4;
            continue;
        }
        return false;
    }
    return true;
}

bool isEmojiCodePoint(uint32_t cp) noexcept {
    return (cp >= 0x1F300u && cp <= 0x1FAFFu) ||
           (cp >= 0x1F1E6u && cp <= 0x1F1FFu) ||
           (cp >= 0x2600u && cp <= 0x27BFu) ||
           (cp >= 0x1F000u && cp <= 0x1F02Fu) ||
           cp == 0xFE0Fu;
}

bool containsNativeUnicodeEmoji(std::string_view sv) noexcept {
    const unsigned char* bytes = reinterpret_cast<const unsigned char*>(sv.data());
    const std::size_t n = sv.size();
    std::size_t i = 0;
    while (i < n) {
        const unsigned char c = bytes[i];
        uint32_t cp = 0;
        if (c <= 0x7Fu) {
            cp = c;
            ++i;
        } else if ((c & 0xE0u) == 0xC0u && i + 1 < n) {
            cp = ((static_cast<uint32_t>(c & 0x1Fu)) << 6) |
                 static_cast<uint32_t>(bytes[i + 1] & 0x3Fu);
            i += 2;
        } else if ((c & 0xF0u) == 0xE0u && i + 2 < n) {
            cp = ((static_cast<uint32_t>(c & 0x0Fu)) << 12) |
                 ((static_cast<uint32_t>(bytes[i + 1] & 0x3Fu)) << 6) |
                 static_cast<uint32_t>(bytes[i + 2] & 0x3Fu);
            i += 3;
        } else if ((c & 0xF8u) == 0xF0u && i + 3 < n) {
            cp = ((static_cast<uint32_t>(c & 0x07u)) << 18) |
                 ((static_cast<uint32_t>(bytes[i + 1] & 0x3Fu)) << 12) |
                 ((static_cast<uint32_t>(bytes[i + 2] & 0x3Fu)) << 6) |
                 static_cast<uint32_t>(bytes[i + 3] & 0x3Fu);
            i += 4;
        } else {
            ++i;
            continue;
        }
        if (isEmojiCodePoint(cp)) {
            return true;
        }
    }
    return false;
}

bool readBoundedCustomPackFile(const std::filesystem::path& filePath,
                               std::string& outContent,
                               uint64_t* outFileSize = nullptr,
                               int64_t* outModifiedUnix = nullptr) {
    if (filePath.empty()) return false;
    WIN32_FILE_ATTRIBUTE_DATA fad{};
    if (!GetFileAttributesExW(filePath.c_str(), GetFileExInfoStandard, &fad)) {
        return false;
    }
    if ((fad.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0 ||
        (fad.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0) {
        return false;
    }
    ULARGE_INTEGER sz{};
    sz.LowPart = fad.nFileSizeLow;
    sz.HighPart = fad.nFileSizeHigh;
    if (sz.QuadPart == 0 || sz.QuadPart > UiI18n::kMaxCustomLanguagePackBytes) {
        return false;
    }
    if (outFileSize) {
        *outFileSize = sz.QuadPart;
    }
    if (outModifiedUnix) {
        ULARGE_INTEGER ft{};
        ft.LowPart = fad.ftLastWriteTime.dwLowDateTime;
        ft.HighPart = fad.ftLastWriteTime.dwHighDateTime;
        constexpr uint64_t kWindowsToUnixEpochTicks = 116444736000000000ULL;
        constexpr uint64_t kTicksPerSecond = 10000000ULL;
        *outModifiedUnix = (ft.QuadPart > kWindowsToUnixEpochTicks)
            ? static_cast<int64_t>((ft.QuadPart - kWindowsToUnixEpochTicks) / kTicksPerSecond)
            : 0;
    }
    std::ifstream ifs(filePath, std::ios::binary);
    if (!ifs.is_open()) return false;
    outContent.resize(static_cast<std::size_t>(sz.QuadPart));
    ifs.read(outContent.data(), static_cast<std::streamsize>(outContent.size()));
    const std::streamsize got = ifs.gcount();
    if (got <= 0) {
        outContent.clear();
        return false;
    }
    outContent.resize(static_cast<std::size_t>(got));
    return outContent.size() <= UiI18n::kMaxCustomLanguagePackBytes;
}

std::string_view stripOptionalUtf8Bom(std::string_view raw) noexcept {
    if (raw.size() >= 3 &&
        static_cast<unsigned char>(raw[0]) == 0xEFu &&
        static_cast<unsigned char>(raw[1]) == 0xBBu &&
        static_cast<unsigned char>(raw[2]) == 0xBFu) {
        return raw.substr(3);
    }
    return raw;
}

std::vector<std::string> extractPositionalPlaceholders(std::string_view text) {
    std::vector<std::string> out;
    for (std::size_t i = 0; i < text.size(); ++i) {
        if (text[i] != '{') continue;
        std::size_t j = i + 1;
        while (j < text.size() && text[j] >= '0' && text[j] <= '9') {
            ++j;
        }
        if (j > i + 1 && j < text.size() && text[j] == '}') {
            out.emplace_back(text.substr(i, j - i + 1));
            i = j;
        }
    }
    std::sort(out.begin(), out.end());
    return out;
}

bool isPrintfConversionChar(char c) noexcept {
    switch (c) {
        case 'd': case 'i': case 'u': case 'o': case 'x': case 'X':
        case 'f': case 'F': case 'e': case 'E': case 'g': case 'G':
        case 'a': case 'A': case 'c': case 's': case 'p': case 'n':
        case 'S':
            return true;
        default:
            return false;
    }
}

std::vector<std::string> extractPrintfPlaceholders(std::string_view text,
                                                   bool& outHasUnsafePercentN,
                                                   bool& outHasDanglingPercent) {
    outHasUnsafePercentN = false;
    outHasDanglingPercent = false;
    std::vector<std::string> out;
    const std::size_t n = text.size();
    for (std::size_t i = 0; i < n; ) {
        if (text[i] != '%') {
            ++i;
            continue;
        }
        if (i + 1 >= n) {
            outHasDanglingPercent = true;
            break;
        }
        if (text[i + 1] == '%') {
            i += 2;
            continue;
        }
        std::size_t j = i + 1;
        while (j < n && (text[j] == '-' || text[j] == '+' || text[j] == ' ' ||
                         text[j] == '#' || text[j] == '0')) {
            ++j;
        }
        while (j < n && text[j] >= '0' && text[j] <= '9') {
            ++j;
        }
        if (j < n && text[j] == '.') {
            ++j;
            while (j < n && text[j] >= '0' && text[j] <= '9') {
                ++j;
            }
        }
        if (j + 2 < n && text[j] == 'I' &&
            ((text[j + 1] == '6' && text[j + 2] == '4') ||
             (text[j + 1] == '3' && text[j + 2] == '2'))) {
            j += 3;
        } else if (j + 1 < n && ((text[j] == 'h' && text[j + 1] == 'h') ||
                                 (text[j] == 'l' && text[j + 1] == 'l'))) {
            j += 2;
        } else if (j < n && (text[j] == 'h' || text[j] == 'l' || text[j] == 'z' ||
                             text[j] == 't' || text[j] == 'j' || text[j] == 'L' ||
                             text[j] == 'I')) {
            ++j;
        }
        if (j < n && isPrintfConversionChar(text[j])) {
            if (text[j] == 'n') {
                outHasUnsafePercentN = true;
            }
            out.emplace_back(text.substr(i, j - i + 1));
            i = j + 1;
        } else {
            outHasDanglingPercent = true;
            ++i;
        }
    }
    return out;
}

bool checkUiInterpolationSyntax(std::string_view text, std::string& outErrKind) {
    bool inExpr = false;
    std::size_t exprStart = 0;
    for (std::size_t i = 0; i < text.size(); ) {
        if (i + 1 < text.size() && text[i] == '{' && text[i + 1] == '{') {
            if (inExpr) {
                outErrKind = "unclosed '{{'";
                return false;
            }
            inExpr = true;
            exprStart = i + 2;
            i += 2;
        } else if (i + 1 < text.size() && text[i] == '}' && text[i + 1] == '}') {
            if (!inExpr) {
                outErrKind = "unmatched '}}'";
                return false;
            }
            const std::string_view inner = text.substr(exprStart, i - exprStart);
            bool hasNonSpace = false;
            for (unsigned char ch : inner) {
                if (!std::isspace(ch)) {
                    hasNonSpace = true;
                    break;
                }
            }
            if (!hasNonSpace) {
                outErrKind = "empty '{{}}'";
                return false;
            }
            inExpr = false;
            i += 2;
        } else {
            ++i;
        }
    }
    if (inExpr) {
        outErrKind = "unclosed '{{'";
        return false;
    }
    return true;
}

void validateUiTreeRecursive(const nlohmann::json& node,
                             const std::string& prefix,
                             int depth,
                             CustomLanguagePackValidationResult& res,
                             std::size_t& emojiWarningCount) {
    constexpr int kMaxUiNestingDepth = 16;
    if (depth > kMaxUiNestingDepth) {
        res.errors.push_back("UI object nesting exceeds maximum depth (16) at: " + prefix);
        return;
    }
    for (auto it = node.begin(); it != node.end(); ++it) {
        const std::string keyPath = prefix.empty() ? it.key() : (prefix + "." + it.key());
        const auto& val = it.value();
        if (val.is_object()) {
            validateUiTreeRecursive(val, keyPath, depth + 1, res, emojiWarningCount);
        } else if (val.is_string()) {
            const std::string& text = val.get_ref<const std::string&>();
            if (!text.empty()) {
                ++res.uiEntryCount;
            }
            std::string interpErr;
            if (!checkUiInterpolationSyntax(text, interpErr)) {
                res.errors.push_back("Invalid interpolation (" + interpErr + ") in ui key \"" + keyPath + "\"");
            }
            if (containsNativeUnicodeEmoji(text)) {
                ++emojiWarningCount;
                if (emojiWarningCount <= 8) {
                    res.warnings.push_back("Native Unicode Emoji detected in ui key \"" + keyPath + "\"");
                }
            }
        } else if (!val.is_null()) {
            res.errors.push_back("Invalid value type in ui key \"" + keyPath + "\" (expected string or object)");
        }
    }
}

std::size_t countUiLeafStringsRecursive(const nlohmann::json& node, int depth = 0) noexcept {
    if (depth > 16 || !node.is_object()) return 0;
    std::size_t count = 0;
    for (auto it = node.begin(); it != node.end(); ++it) {
        if (it.value().is_object()) {
            count += countUiLeafStringsRecursive(it.value(), depth + 1);
        } else if (it.value().is_string() && !it.value().get_ref<const std::string&>().empty()) {
            ++count;
        }
    }
    return count;
}

bool parseMetaFromPackJson(const nlohmann::json& doc,
                           CustomLanguagePackMeta& outMeta,
                           bool& outIsOfficialOverride,
                           std::string& outOfficialTag,
                           std::vector<std::string>* outErrors = nullptr,
                           std::vector<std::string>* outWarnings = nullptr) {
    outMeta = CustomLanguagePackMeta{};
    outIsOfficialOverride = false;
    outOfficialTag.clear();

    if (!doc.is_object()) {
        if (outErrors) outErrors->push_back("Root JSON value must be an object");
        return false;
    }
    if (!doc.contains("schemaVersion") || !doc["schemaVersion"].is_number_integer() ||
        doc["schemaVersion"].get<int>() != UiI18n::kCustomLanguagePackSchemaVersion) {
        if (outErrors) outErrors->push_back("Unsupported or missing schemaVersion (expected 1)");
        return false;
    }
    if (!doc.contains("meta") || !doc["meta"].is_object()) {
        if (outErrors) outErrors->push_back("Missing or invalid meta object");
        return false;
    }
    const auto& metaObj = doc["meta"];
    if (!metaObj.contains("id") || !metaObj["id"].is_string()) {
        if (outErrors) outErrors->push_back("Missing or invalid meta.id");
        return false;
    }
    const std::string rawId = trimAsciiCopy(metaObj["id"].get<std::string>());
    if (!UiI18n::isValidCustomPackId(rawId)) {
        if (outErrors) {
            outErrors->push_back("Invalid meta.id (must be 2-32 ASCII chars matching [A-Za-z0-9][A-Za-z0-9_-]*)");
        }
        return false;
    }

    UiLanguage matchedOfficial = UiLanguage::EnUS;
    if (UiI18n::tryParseOfficialLanguageTag(rawId, matchedOfficial)) {
        outIsOfficialOverride = true;
        outOfficialTag = UiI18n::toCanonicalTag(matchedOfficial);
        outMeta.id = outOfficialTag;
    } else {
        outIsOfficialOverride = false;
        outOfficialTag.clear();
        outMeta.id = rawId;
    }

    // baseLocale：规范化为 16 官方语种之一（模式 A 默认 officialTag，模式 B 默认 en-US）
    std::string defaultBase = outIsOfficialOverride ? outOfficialTag : std::string("en-US");
    if (metaObj.contains("baseLocale") && !metaObj["baseLocale"].is_null()) {
        if (!metaObj["baseLocale"].is_string()) {
            if (outErrors) outErrors->push_back("meta.baseLocale must be a string");
            return false;
        }
        const std::string rawBase = trimAsciiCopy(metaObj["baseLocale"].get<std::string>());
        if (rawBase.empty()) {
            outMeta.baseLocale = defaultBase;
        } else {
            UiLanguage parsedBase = UiLanguage::EnUS;
            if (UiI18n::tryParseOfficialLanguageTag(rawBase, parsedBase)) {
                outMeta.baseLocale = UiI18n::toCanonicalTag(parsedBase);
            } else {
                outMeta.baseLocale = defaultBase;
                if (outWarnings) {
                    outWarnings->push_back("Unknown meta.baseLocale \"" + rawBase + "\", falling back to " + defaultBase);
                }
            }
        }
    } else {
        outMeta.baseLocale = defaultBase;
    }

    const UiLanguage baseEnum = UiI18n::parseLanguageTag(outMeta.baseLocale);
    const std::string defaultDir = UiI18n::isRtlLanguage(baseEnum) ? "rtl" : "ltr";

    if (metaObj.contains("dir") && !metaObj["dir"].is_null()) {
        if (!metaObj["dir"].is_string()) {
            if (outErrors) outErrors->push_back("meta.dir must be \"ltr\" or \"rtl\"");
            return false;
        }
        const std::string rawDir = toLowerAscii(metaObj["dir"].get<std::string>());
        if (rawDir.empty()) {
            outMeta.dir = defaultDir;
        } else if (rawDir == "ltr" || rawDir == "rtl") {
            outMeta.dir = rawDir;
        } else {
            if (outErrors) outErrors->push_back("Invalid meta.dir (must be \"ltr\" or \"rtl\")");
            return false;
        }
    } else {
        outMeta.dir = defaultDir;
    }

    if (metaObj.contains("name") && !metaObj["name"].is_null()) {
        if (!metaObj["name"].is_string()) {
            if (outErrors) outErrors->push_back("meta.name must be a string");
            return false;
        }
        outMeta.name = trimAsciiCopy(metaObj["name"].get<std::string>());
    }
    if (metaObj.contains("nativeName") && !metaObj["nativeName"].is_null()) {
        if (!metaObj["nativeName"].is_string()) {
            if (outErrors) outErrors->push_back("meta.nativeName must be a string");
            return false;
        }
        outMeta.nativeName = trimAsciiCopy(metaObj["nativeName"].get<std::string>());
    }
    if (outMeta.name.empty() && !outMeta.nativeName.empty()) {
        outMeta.name = outMeta.nativeName;
    }
    if (outMeta.nativeName.empty() && !outMeta.name.empty()) {
        outMeta.nativeName = outMeta.name;
    }
    if (outMeta.name.empty()) {
        outMeta.name = outIsOfficialOverride ? UiI18n::toOfficialEnglishName(matchedOfficial) : outMeta.id;
        outMeta.nativeName = outIsOfficialOverride ? UiI18n::toOfficialNativeName(matchedOfficial) : outMeta.id;
    }
    if (outWarnings) {
        if (containsNativeUnicodeEmoji(outMeta.name) || containsNativeUnicodeEmoji(outMeta.nativeName)) {
            outWarnings->push_back("Native Unicode Emoji detected in meta.name/nativeName");
        }
    }

    if (metaObj.contains("appVersion") && metaObj["appVersion"].is_string()) {
        outMeta.appVersion = trimAsciiCopy(metaObj["appVersion"].get<std::string>());
    }
    if (metaObj.contains("author") && metaObj["author"].is_string()) {
        outMeta.author = trimAsciiCopy(metaObj["author"].get<std::string>());
    }
    return true;
}

bool loadPackMetaFromFile(const std::filesystem::path& packPath,
                          CustomLanguagePackMeta& outMeta,
                          bool& outIsOfficialOverride,
                          std::string& outOfficialTag) {
    std::string raw;
    if (!readBoundedCustomPackFile(packPath, raw)) {
        return false;
    }
    const std::string_view stripped = stripOptionalUtf8Bom(raw);
    if (!isValidUtf8(stripped)) {
        return false;
    }
    const auto doc = nlohmann::json::parse(stripped.begin(), stripped.end(), nullptr, false);
    if (doc.is_discarded()) {
        return false;
    }
    return parseMetaFromPackJson(doc, outMeta, outIsOfficialOverride, outOfficialTag);
}

std::shared_ptr<const NativeCatalog> loadCustomNativeOverlayFromDisk(const std::filesystem::path& packPath) {
    auto cat = std::make_shared<NativeCatalog>();
    std::string raw;
    if (!readBoundedCustomPackFile(packPath, raw)) {
        return cat;
    }
    const std::string_view stripped = stripOptionalUtf8Bom(raw);
    if (!isValidUtf8(stripped)) {
        return cat;
    }
    try {
        const auto doc = nlohmann::json::parse(stripped.begin(), stripped.end(), nullptr, false);
        if (doc.is_discarded() || !doc.is_object() ||
            !doc.contains("native") || !doc["native"].is_object()) {
            return cat;
        }
        const auto& nativeObj = doc["native"];
        cat->entries.reserve(nativeObj.size());
        for (auto it = nativeObj.begin(); it != nativeObj.end(); ++it) {
            if (!it.value().is_string()) continue;
            const std::string& key = it.key();
            const std::string& val = it.value().get_ref<const std::string&>();
            if (key.empty() || val.empty()) continue;
            cat->entries.emplace(key, TranslatedEntry{val, WinUtils::utf8ToWstring(val)});
        }
        cat->loaded = !cat->entries.empty();
    } catch (...) {
    }
    return cat;
}

void invalidateActiveCustomLocked(I18nState& st) noexcept {
    st.activeCustom = ActiveCustomSlot{};
    st.cachedHasCustomPack.store(false, std::memory_order_release);
    st.cachedConfigVersion.store(0, std::memory_order_release);
    st.cachedCustomPackGen.store(0, std::memory_order_release);
    st.customPackGeneration.fetch_add(1, std::memory_order_acq_rel);
}

struct ActiveLanguageSnapshot {
    UiLanguage effectiveLang = UiLanguage::EnUS;
    bool hasCustomPack = false;
    bool isExtension = false;
    bool isRtl = false;
    CustomLanguagePackMeta meta;
    std::filesystem::path packFilePath;
};

ActiveLanguageSnapshot resolveActiveLanguageSnapshot() {
    auto& st = state();
    bool isTest = false;
    std::string rawSetting;
    uint64_t cfgVer = 0;

    if (st.hasTestOverrideFast.load(std::memory_order_acquire)) {
        std::shared_lock<std::shared_mutex> rlock(st.mutex);
        if (st.hasTestOverride) {
            isTest = true;
            rawSetting = st.testOverrideLang;
        }
    }
    if (!isTest) {
        cfgVer = ConfigManager::instance().version();
        rawSetting = ConfigManager::instance().get<std::string>("/general/language", "auto");
    }

    const uint64_t gen = st.customPackGeneration.load(std::memory_order_acquire);
    {
        std::shared_lock<std::shared_mutex> rlock(st.mutex);
        if (st.activeCustom.resolved &&
            st.activeCustom.keySetting == rawSetting &&
            st.cachedCustomPackGen.load(std::memory_order_acquire) == gen) {
            return ActiveLanguageSnapshot{
                st.activeCustom.effectiveLang,
                st.activeCustom.hasPack,
                st.activeCustom.isExtension,
                st.activeCustom.isRtl,
                st.activeCustom.meta,
                st.activeCustom.packFilePath
            };
        }
    }

    // 无锁磁盘探测（仅按需检查当前单一活跃语言，无自定义包目录时仅 1 次 GetFileAttributesW 后即缓存）
    ActiveCustomSlot probed{};
    probed.resolved = true;
    probed.keySetting = rawSetting;

    const std::filesystem::path customDir = UiI18n::getCustomLanguagePackDirectory();
    const DWORD dirAttrs = customDir.empty() ? INVALID_FILE_ATTRIBUTES : GetFileAttributesW(customDir.c_str());
    const bool customDirExists = (dirAttrs != INVALID_FILE_ATTRIBUTES) &&
                                 ((dirAttrs & FILE_ATTRIBUTE_DIRECTORY) != 0);

    const std::string extId = UiI18n::extractCustomPackId(rawSetting);
    if (!extId.empty()) {
        probed.isExtension = true;
        probed.effectiveLang = UiLanguage::EnUS;
        probed.isRtl = false;
        if (customDirExists) {
            const std::filesystem::path candidate = UiI18n::resolveCustomPackFilePath(extId);
            bool isOfficial = false;
            std::string officialTag;
            CustomLanguagePackMeta parsedMeta;
            if (!candidate.empty() && loadPackMetaFromFile(candidate, parsedMeta, isOfficial, officialTag)) {
                probed.hasPack = true;
                probed.meta = std::move(parsedMeta);
                probed.packFilePath = candidate;
                probed.effectiveLang = UiI18n::parseLanguageTag(probed.meta.baseLocale);
                probed.isRtl = (probed.meta.dir == "rtl");
            }
        }
    } else {
        probed.isExtension = false;
        probed.effectiveLang = UiI18n::isFollowSystemSetting(rawSetting)
            ? UiI18n::detectSystemLanguage()
            : UiI18n::parseLanguageTag(rawSetting);
        probed.isRtl = UiI18n::isRtlLanguage(probed.effectiveLang);
        if (customDirExists) {
            const char* canonicalTag = UiI18n::toCanonicalTag(probed.effectiveLang);
            const std::filesystem::path candidate = customDir / WinUtils::utf8ToPath(std::string(canonicalTag) + ".t3klang.json");
            const DWORD fileAttrs = GetFileAttributesW(candidate.c_str());
            if (fileAttrs != INVALID_FILE_ATTRIBUTES &&
                (fileAttrs & FILE_ATTRIBUTE_DIRECTORY) == 0 &&
                (fileAttrs & FILE_ATTRIBUTE_REPARSE_POINT) == 0) {
                bool isOfficial = false;
                std::string officialTag;
                CustomLanguagePackMeta parsedMeta;
                if (loadPackMetaFromFile(candidate, parsedMeta, isOfficial, officialTag)) {
                    probed.hasPack = true;
                    probed.meta = std::move(parsedMeta);
                    probed.packFilePath = candidate;
                    probed.isRtl = (probed.meta.dir == "rtl");
                }
            }
        }
    }

    {
        std::unique_lock<std::shared_mutex> wlock(st.mutex);
        if (st.customPackGeneration.load(std::memory_order_acquire) == gen) {
            // 若旧槽命中了完全相同的 packFilePath，保留已加载的 nativeOverlay；否则丢弃旧覆盖层
            const bool samePack = st.activeCustom.hasPack && probed.hasPack &&
                                  st.activeCustom.packFilePath == probed.packFilePath;
            if (samePack) {
                probed.nativeOverlay = st.activeCustom.nativeOverlay;
                probed.nativeAttempted = st.activeCustom.nativeAttempted;
            }
            st.activeCustom = probed;
            st.cachedEffectiveLang.store(static_cast<uint8_t>(probed.effectiveLang), std::memory_order_relaxed);
            st.cachedHasCustomPack.store(probed.hasPack, std::memory_order_relaxed);
            st.cachedEffectiveRtl.store(probed.isRtl, std::memory_order_relaxed);
            st.cachedCustomPackGen.store(gen, std::memory_order_release);
            if (!isTest) {
                st.cachedConfigVersion.store(cfgVer, std::memory_order_release);
            }
        }
    }

    return ActiveLanguageSnapshot{
        probed.effectiveLang,
        probed.hasPack,
        probed.isExtension,
        probed.isRtl,
        std::move(probed.meta),
        std::move(probed.packFilePath)
    };
}

std::shared_ptr<const NativeCatalog> getOrLoadActiveCustomNativeOverlay(const ActiveLanguageSnapshot& snap) {
    if (!snap.hasCustomPack || snap.packFilePath.empty()) {
        return nullptr;
    }
    auto& st = state();
    {
        std::shared_lock<std::shared_mutex> rlock(st.mutex);
        if (st.activeCustom.hasPack &&
            st.activeCustom.packFilePath == snap.packFilePath &&
            st.activeCustom.nativeAttempted) {
            return st.activeCustom.nativeOverlay;
        }
    }

    auto loaded = loadCustomNativeOverlayFromDisk(snap.packFilePath);

    std::unique_lock<std::shared_mutex> wlock(st.mutex);
    if (st.activeCustom.hasPack && st.activeCustom.packFilePath == snap.packFilePath) {
        if (!st.activeCustom.nativeAttempted) {
            st.activeCustom.nativeOverlay = loaded;
            st.activeCustom.nativeAttempted = true;
        }
        return st.activeCustom.nativeOverlay;
    }
    return loaded;
}

bool isPureAsciiWithLetter(std::string_view sv) noexcept {
    bool hasAsciiLetter = false;
    for (unsigned char ch : sv) {
        if (ch >= 0x80u) {
            return false;
        }
        if ((ch >= 'A' && ch <= 'Z') || (ch >= 'a' && ch <= 'z')) {
            hasAsciiLetter = true;
        }
    }
    return hasAsciiLetter;
}

const TranslatedEntry* lookupEntryInCatalog(const std::shared_ptr<const NativeCatalog>& cat,
                                            std::string_view zhUtf8,
                                            std::string_view enUtf8) {
    if (!cat || !cat->loaded) return nullptr;
    if (!zhUtf8.empty()) {
        const std::string composite = buildCompositeKey(zhUtf8, enUtf8);
        if (const auto it = cat->entries.find(composite); it != cat->entries.end()) {
            return &it->second;
        }
    }
    if (const auto it = cat->entries.find(std::string(enUtf8)); it != cat->entries.end()) {
        return &it->second;
    }
    return nullptr;
}

const TranslatedEntry* lookupCustomOverlayEntry(const std::shared_ptr<const NativeCatalog>& overlay,
                                                UiLanguage targetLang,
                                                std::string_view zhUtf8,
                                                std::string_view enUtf8) {
    if (!overlay || !overlay->loaded) return nullptr;
    if (!zhUtf8.empty()) {
        const std::string composite = buildCompositeKey(zhUtf8, enUtf8);
        if (const auto it = overlay->entries.find(composite); it != overlay->entries.end()) {
            if (!UiI18n::isUntranslatedIdentityNativeOverlayEntry(
                    targetLang, composite, it->second.utf8, zhUtf8, enUtf8)) {
                return &it->second;
            }
            return nullptr;
        }
    }
    const std::string enKey(enUtf8);
    if (const auto it = overlay->entries.find(enKey); it != overlay->entries.end()) {
        if (!UiI18n::isUntranslatedIdentityNativeOverlayEntry(
                targetLang, enKey, it->second.utf8, zhUtf8, enUtf8)) {
            return &it->second;
        }
    }
    return nullptr;
}

}  // namespace

bool UiI18n::isFollowSystemSetting(std::string_view rawSetting) noexcept {
    const std::string lower = toLowerAscii(rawSetting);
    return lower.empty() || lower == "auto" || lower == "system";
}

bool UiI18n::isValidCustomPackId(std::string_view id) noexcept {
    if (id.size() < 2u || id.size() > 32u) {
        return false;
    }
    const unsigned char first = static_cast<unsigned char>(id[0]);
    const bool firstOk = (first >= 'A' && first <= 'Z') ||
                         (first >= 'a' && first <= 'z') ||
                         (first >= '0' && first <= '9');
    if (!firstOk) {
        return false;
    }
    for (std::size_t i = 1; i < id.size(); ++i) {
        const unsigned char c = static_cast<unsigned char>(id[i]);
        const bool ok = (c >= 'A' && c <= 'Z') ||
                        (c >= 'a' && c <= 'z') ||
                        (c >= '0' && c <= '9') ||
                        c == '_' || c == '-';
        if (!ok) {
            return false;
        }
    }
    return true;
}

std::string UiI18n::extractCustomPackId(std::string_view rawSetting) {
    const std::string trimmed = trimAsciiCopy(rawSetting);
    constexpr std::string_view kPrefix = "custom:";
    if (trimmed.size() <= kPrefix.size()) {
        return {};
    }
    for (std::size_t i = 0; i < kPrefix.size(); ++i) {
        if (static_cast<char>(std::tolower(static_cast<unsigned char>(trimmed[i]))) != kPrefix[i]) {
            return {};
        }
    }
    const std::string_view idView(trimmed.data() + kPrefix.size(), trimmed.size() - kPrefix.size());
    if (!isValidCustomPackId(idView)) {
        return {};
    }
    return std::string(idView);
}

bool UiI18n::isCustomLanguageSetting(std::string_view rawSetting) noexcept {
    try {
        return !extractCustomPackId(rawSetting).empty();
    } catch (...) {
        return false;
    }
}

std::filesystem::path UiI18n::getCustomLanguagePackDirectory() {
    auto& st = state();
    {
        std::shared_lock<std::shared_mutex> rlock(st.mutex);
        if (!st.testCustomPackDir.empty()) {
            return st.testCustomPackDir;
        }
    }
    const auto cfgFile = ConfigManager::instance().configFilePath();
    if (!cfgFile.empty()) {
        const auto cfgDir = cfgFile.parent_path();
        if (!cfgDir.empty()) {
            // 安装版与便携版配置文件均位于 <appData>/config/config.json ->
            // 数据根目录为 <appData>，自定义语言包落在 <appData>/locales/custom；
            // 若测试将 ConfigManager 初始化至自定义根目录（非 config 子目录），则落在 <cfgDir>/locales/custom。
            if (equalsIgnoreCaseAscii(cfgDir.filename().wstring(), L"config") &&
                !cfgDir.parent_path().empty()) {
                return cfgDir.parent_path() / L"locales" / L"custom";
            }
            return cfgDir / L"locales" / L"custom";
        }
    }
    return WinUtils::getAppDataDirectory() / L"locales" / L"custom";
}

void UiI18n::setCustomLanguagePackDirectoryForTest(const std::filesystem::path& dir) {
    auto& st = state();
    std::unique_lock<std::shared_mutex> wlock(st.mutex);
    st.testCustomPackDir = dir;
    invalidateActiveCustomLocked(st);
}

std::filesystem::path UiI18n::resolveCustomPackFilePath(std::string_view id) {
    const std::string trimmed = trimAsciiCopy(id);
    if (!isValidCustomPackId(trimmed)) {
        return {};
    }
    std::string canonicalFileStem = trimmed;
    UiLanguage officialLang = UiLanguage::EnUS;
    if (tryParseOfficialLanguageTag(trimmed, officialLang)) {
        canonicalFileStem = toCanonicalTag(officialLang);
    }
    const auto customDir = getCustomLanguagePackDirectory();
    if (customDir.empty()) {
        return {};
    }
    return customDir / WinUtils::utf8ToPath(canonicalFileStem + ".t3klang.json");
}

bool UiI18n::tryParseOfficialLanguageTag(std::string_view tag, UiLanguage& outLang) noexcept {
    const std::string lower = toLowerAscii(tag);
    if (lower == "zh" || lower == "zh-cn" || lower == "zh-sg" || lower == "zh-hans") {
        outLang = UiLanguage::ZhCN;
        return true;
    }
    if (lower == "zh-tw" || lower == "zh-hk" || lower == "zh-mo" || lower == "zh-hant") {
        outLang = UiLanguage::ZhTW;
        return true;
    }
    if (lower == "en" || lower == "en-us" || lower == "en-gb") {
        outLang = UiLanguage::EnUS;
        return true;
    }
    if (lower == "ja" || lower == "ja-jp") {
        outLang = UiLanguage::JaJP;
        return true;
    }
    if (lower == "ko" || lower == "ko-kr") {
        outLang = UiLanguage::KoKR;
        return true;
    }
    if (lower == "ru" || lower == "ru-ru") {
        outLang = UiLanguage::RuRU;
        return true;
    }
    if (lower == "pt" || lower == "pt-br" || lower == "pt-pt") {
        outLang = UiLanguage::PtBR;
        return true;
    }
    if (lower == "es" || lower == "es-es" || lower == "es-419" || lower == "es-mx") {
        outLang = UiLanguage::EsES;
        return true;
    }
    if (lower == "de" || lower == "de-de" || lower == "de-at" || lower == "de-ch") {
        outLang = UiLanguage::DeDE;
        return true;
    }
    if (lower == "fr" || lower == "fr-fr" || lower == "fr-ca" || lower == "fr-be" || lower == "fr-ch") {
        outLang = UiLanguage::FrFR;
        return true;
    }
    if (lower == "pl" || lower == "pl-pl") {
        outLang = UiLanguage::PlPL;
        return true;
    }
    if (lower == "tr" || lower == "tr-tr") {
        outLang = UiLanguage::TrTR;
        return true;
    }
    if (lower == "vi" || lower == "vi-vn") {
        outLang = UiLanguage::ViVN;
        return true;
    }
    if (lower == "it" || lower == "it-it" || lower == "it-ch") {
        outLang = UiLanguage::ItIT;
        return true;
    }
    if (lower == "id" || lower == "id-id" || lower == "in" || lower == "in-id") {
        outLang = UiLanguage::IdID;
        return true;
    }
    if (lower == "ar" || lower == "ar-sa" || lower == "ar-eg" || lower == "ar-ae") {
        outLang = UiLanguage::ArSA;
        return true;
    }
    return false;
}

bool UiI18n::isSupportedLanguageSetting(std::string_view rawSetting) noexcept {
    try {
        const std::string lower = toLowerAscii(rawSetting);
        if (lower.empty() || lower == "auto" || lower == "system") return true;
        UiLanguage official = UiLanguage::EnUS;
        if (tryParseOfficialLanguageTag(lower, official)) {
            return true;
        }
        const std::string customId = extractCustomPackId(rawSetting);
        if (!customId.empty()) {
            const auto packPath = resolveCustomPackFilePath(customId);
            if (packPath.empty()) return false;
            const DWORD attrs = GetFileAttributesW(packPath.c_str());
            return attrs != INVALID_FILE_ATTRIBUTES &&
                   (attrs & FILE_ATTRIBUTE_DIRECTORY) == 0 &&
                   (attrs & FILE_ATTRIBUTE_REPARSE_POINT) == 0;
        }
        return false;
    } catch (...) {
        return false;
    }
}

UiLanguage UiI18n::parseLanguageTag(std::string_view tag) noexcept {
    const std::string lower = toLowerAscii(tag);
    const std::string_view primary = extractPrimarySubtag(lower);
    if (primary == "zh") {
        if (lower.find("tw") != std::string::npos ||
            lower.find("hk") != std::string::npos ||
            lower.find("mo") != std::string::npos ||
            lower.find("hant") != std::string::npos) {
            return UiLanguage::ZhTW;
        }
        return UiLanguage::ZhCN;
    }
    if (primary == "ja") return UiLanguage::JaJP;
    if (primary == "ko") return UiLanguage::KoKR;
    if (primary == "ru") return UiLanguage::RuRU;
    if (primary == "pt") return UiLanguage::PtBR;
    if (primary == "es") return UiLanguage::EsES;
    if (primary == "de") return UiLanguage::DeDE;
    if (primary == "fr") return UiLanguage::FrFR;
    if (primary == "pl") return UiLanguage::PlPL;
    if (primary == "tr") return UiLanguage::TrTR;
    if (primary == "vi") return UiLanguage::ViVN;
    if (primary == "it") return UiLanguage::ItIT;
    if (primary == "id" || primary == "in") return UiLanguage::IdID;
    if (primary == "ar") return UiLanguage::ArSA;
    return UiLanguage::EnUS;
}

bool UiI18n::isRtlLanguage(UiLanguage lang) noexcept {
    return lang == UiLanguage::ArSA;
}

bool UiI18n::isRtlLanguage() noexcept {
    return isEffectiveLanguageRtl();
}

bool UiI18n::isEffectiveLanguageRtl() noexcept {
    try {
        auto& st = state();
        if (!st.hasTestOverrideFast.load(std::memory_order_acquire)) {
            const uint64_t cfgVer = ConfigManager::instance().version();
            const uint64_t gen = st.customPackGeneration.load(std::memory_order_acquire);
            if (cfgVer != 0 &&
                st.cachedConfigVersion.load(std::memory_order_acquire) == cfgVer &&
                st.cachedCustomPackGen.load(std::memory_order_acquire) == gen) {
                return st.cachedEffectiveRtl.load(std::memory_order_relaxed);
            }
        }
        return resolveActiveLanguageSnapshot().isRtl;
    } catch (...) {
        return false;
    }
}

const char* UiI18n::toCanonicalTag(UiLanguage lang) noexcept {
    switch (lang) {
        case UiLanguage::ZhCN: return "zh-CN";
        case UiLanguage::ZhTW: return "zh-TW";
        case UiLanguage::EnUS: return "en-US";
        case UiLanguage::JaJP: return "ja-JP";
        case UiLanguage::KoKR: return "ko-KR";
        case UiLanguage::RuRU: return "ru-RU";
        case UiLanguage::PtBR: return "pt-BR";
        case UiLanguage::EsES: return "es-ES";
        case UiLanguage::DeDE: return "de-DE";
        case UiLanguage::FrFR: return "fr-FR";
        case UiLanguage::PlPL: return "pl-PL";
        case UiLanguage::TrTR: return "tr-TR";
        case UiLanguage::ViVN: return "vi-VN";
        case UiLanguage::ItIT: return "it-IT";
        case UiLanguage::IdID: return "id-ID";
        case UiLanguage::ArSA: return "ar-SA";
    }
    return "en-US";
}

const char* UiI18n::toOfficialEnglishName(UiLanguage lang) noexcept {
    switch (lang) {
        case UiLanguage::ZhCN: return "Chinese (Simplified)";
        case UiLanguage::ZhTW: return "Chinese (Traditional)";
        case UiLanguage::EnUS: return "English";
        case UiLanguage::JaJP: return "Japanese";
        case UiLanguage::KoKR: return "Korean";
        case UiLanguage::RuRU: return "Russian";
        case UiLanguage::PtBR: return "Portuguese (Brazil)";
        case UiLanguage::EsES: return "Spanish";
        case UiLanguage::DeDE: return "German";
        case UiLanguage::FrFR: return "French";
        case UiLanguage::PlPL: return "Polish";
        case UiLanguage::TrTR: return "Turkish";
        case UiLanguage::ViVN: return "Vietnamese";
        case UiLanguage::ItIT: return "Italian";
        case UiLanguage::IdID: return "Indonesian";
        case UiLanguage::ArSA: return "Arabic";
    }
    return "English";
}

const char* UiI18n::toOfficialNativeName(UiLanguage lang) noexcept {
    switch (lang) {
        case UiLanguage::ZhCN: return "简体中文";
        case UiLanguage::ZhTW: return "繁體中文";
        case UiLanguage::EnUS: return "English";
        case UiLanguage::JaJP: return "日本語";
        case UiLanguage::KoKR: return "한국어";
        case UiLanguage::RuRU: return "Русский";
        case UiLanguage::PtBR: return "Português (Brasil)";
        case UiLanguage::EsES: return "Español";
        case UiLanguage::DeDE: return "Deutsch";
        case UiLanguage::FrFR: return "Français";
        case UiLanguage::PlPL: return "Polski";
        case UiLanguage::TrTR: return "Türkçe";
        case UiLanguage::ViVN: return "Tiếng Việt";
        case UiLanguage::ItIT: return "Italiano";
        case UiLanguage::IdID: return "Bahasa Indonesia";
        case UiLanguage::ArSA: return "العربية";
    }
    return "English";
}

const wchar_t* UiI18n::toLocaleNameW(UiLanguage lang) noexcept {
    switch (lang) {
        case UiLanguage::ZhCN: return L"zh-CN";
        case UiLanguage::ZhTW: return L"zh-TW";
        case UiLanguage::EnUS: return L"en-US";
        case UiLanguage::JaJP: return L"ja-JP";
        case UiLanguage::KoKR: return L"ko-KR";
        case UiLanguage::RuRU: return L"ru-RU";
        case UiLanguage::PtBR: return L"pt-BR";
        case UiLanguage::EsES: return L"es-ES";
        case UiLanguage::DeDE: return L"de-DE";
        case UiLanguage::FrFR: return L"fr-FR";
        case UiLanguage::PlPL: return L"pl-PL";
        case UiLanguage::TrTR: return L"tr-TR";
        case UiLanguage::ViVN: return L"vi-VN";
        case UiLanguage::ItIT: return L"it-IT";
        case UiLanguage::IdID: return L"id-ID";
        case UiLanguage::ArSA: return L"ar-SA";
    }
    return L"en-US";
}

UiLanguage UiI18n::detectSystemLanguage() {
    static const UiLanguage s_systemLanguage = []() {
        const LANGID langId = GetUserDefaultUILanguage();
        wchar_t localeBuf[LOCALE_NAME_MAX_LENGTH] = {};
        if (LCIDToLocaleName(MAKELCID(langId, SORT_DEFAULT), localeBuf, LOCALE_NAME_MAX_LENGTH, 0) > 0) {
            return parseLanguageTag(WinUtils::wstringToUtf8(localeBuf));
        }

        switch (PRIMARYLANGID(langId)) {
            case LANG_CHINESE: {
                const WORD sub = SUBLANGID(langId);
                if (sub == SUBLANG_CHINESE_TRADITIONAL ||
                    sub == SUBLANG_CHINESE_HONGKONG ||
                    sub == SUBLANG_CHINESE_MACAU) {
                    return UiLanguage::ZhTW;
                }
                return UiLanguage::ZhCN;
            }
            case LANG_JAPANESE: return UiLanguage::JaJP;
            case LANG_KOREAN: return UiLanguage::KoKR;
            case LANG_RUSSIAN: return UiLanguage::RuRU;
            case LANG_PORTUGUESE: return UiLanguage::PtBR;
            case LANG_SPANISH: return UiLanguage::EsES;
            case LANG_GERMAN: return UiLanguage::DeDE;
            case LANG_FRENCH: return UiLanguage::FrFR;
            case LANG_POLISH: return UiLanguage::PlPL;
            case LANG_TURKISH: return UiLanguage::TrTR;
            case LANG_VIETNAMESE: return UiLanguage::ViVN;
            case LANG_ITALIAN: return UiLanguage::ItIT;
            case LANG_INDONESIAN: return UiLanguage::IdID;
            case LANG_ARABIC: return UiLanguage::ArSA;
            default: return UiLanguage::EnUS;
        }
    }();
    return s_systemLanguage;
}

std::string UiI18n::getSystemLanguageTag() {
    return toCanonicalTag(detectSystemLanguage());
}

std::string UiI18n::getRawSystemLocaleTag() {
    static const std::string s_rawLocale = queryRawSystemLocaleTagImpl();
    return s_rawLocale;
}

std::string UiI18n::normalizeOsPrimaryLangBucket(std::string_view rawLocaleTag) {
    const std::string lower = toLowerAscii(rawLocaleTag);
    if (lower.empty()) return "other";
    const std::string_view primary = extractPrimarySubtag(lower);
    if (primary == "zh") {
        if (lower.find("tw") != std::string::npos ||
            lower.find("hk") != std::string::npos ||
            lower.find("mo") != std::string::npos ||
            lower.find("hant") != std::string::npos) {
            return "zh-tw";
        }
        return "zh";
    }
    if (primary == "id" || primary == "in") return "id";
    if (primary == "he" || primary == "iw") return "he";
    static constexpr std::array<std::string_view, 22> kDirectBuckets = {
        "en", "ja", "ko", "ru", "pt", "es",
        "de", "fr", "pl", "tr", "vi", "it", "ar",
        "uk", "nl", "cs", "th", "hi", "sv", "hu", "fa",
        "other"
    };
    for (auto b : kDirectBuckets) {
        if (primary == b) {
            return std::string(b);
        }
    }
    return "other";
}

std::string UiI18n::detectSystemOsPrimaryLangBucket() {
    static const std::string s_osPrimaryBucket = []() -> std::string {
        const LANGID langId = GetUserDefaultUILanguage();
        wchar_t localeBuf[LOCALE_NAME_MAX_LENGTH] = {};
        if (LCIDToLocaleName(MAKELCID(langId, SORT_DEFAULT), localeBuf, LOCALE_NAME_MAX_LENGTH, 0) > 0 &&
            localeBuf[0] != L'\0') {
            return normalizeOsPrimaryLangBucket(WinUtils::wstringToUtf8(localeBuf));
        }

        switch (PRIMARYLANGID(langId)) {
            case LANG_CHINESE: {
                const WORD sub = SUBLANGID(langId);
                if (sub == SUBLANG_CHINESE_TRADITIONAL ||
                    sub == SUBLANG_CHINESE_HONGKONG ||
                    sub == SUBLANG_CHINESE_MACAU) {
                    return "zh-tw";
                }
                return "zh";
            }
            case LANG_ENGLISH:    return "en";
            case LANG_JAPANESE:   return "ja";
            case LANG_KOREAN:     return "ko";
            case LANG_RUSSIAN:    return "ru";
            case LANG_PORTUGUESE: return "pt";
            case LANG_SPANISH:    return "es";
            case LANG_GERMAN:     return "de";
            case LANG_FRENCH:     return "fr";
            case LANG_POLISH:     return "pl";
            case LANG_TURKISH:    return "tr";
            case LANG_VIETNAMESE: return "vi";
            case LANG_ITALIAN:    return "it";
            case LANG_INDONESIAN: return "id";
            case LANG_ARABIC:     return "ar";
            case LANG_UKRAINIAN:  return "uk";
            case LANG_DUTCH:      return "nl";
            case LANG_CZECH:      return "cs";
            case LANG_THAI:       return "th";
            case LANG_HINDI:      return "hi";
            case LANG_SWEDISH:    return "sv";
            case LANG_HUNGARIAN:  return "hu";
            case LANG_HEBREW:     return "he";
            case 0x29:            return "fa"; // LANG_PERSIAN / LANG_FARSI
            default:              return "other";
        }
    }();
    return s_osPrimaryBucket;
}

bool UiI18n::migrateFallbackEnglishPreferenceForSystemLang(UiLanguage detectedSystemLang) {
    if (detectedSystemLang == UiLanguage::EnUS || detectedSystemLang == UiLanguage::ZhCN) {
        return false;
    }
    auto& cfg = ConfigManager::instance();
    if (cfg.get<bool>("/general/languageExplicit", false)) {
        return false;
    }
    const std::string configured = toLowerAscii(cfg.get<std::string>("/general/language", "auto"));
    if (configured != "en" && configured != "en-us") {
        return false;
    }
    const std::string sysTag = toCanonicalTag(detectedSystemLang);
    const std::string migratedTo = cfg.get<std::string>("/general/languageFallbackAutoMigratedTo", "");
    if (migratedTo == sysTag) {
        return false;
    }
    cfg.set<std::string>("/general/language", "auto");
    cfg.set<std::string>("/general/languageFallbackAutoMigratedTo", sysTag);
    state().cachedConfigVersion.store(0, std::memory_order_release);
    return true;
}

bool UiI18n::migrateFallbackEnglishPreferenceIfApplicable() {
    return migrateFallbackEnglishPreferenceForSystemLang(detectSystemLanguage());
}

UiLanguage UiI18n::getEffectiveLanguage() {
    auto& st = state();
    if (!st.hasTestOverrideFast.load(std::memory_order_acquire)) {
        const uint64_t cfgVer = ConfigManager::instance().version();
        const uint64_t gen = st.customPackGeneration.load(std::memory_order_acquire);
        if (cfgVer != 0 &&
            st.cachedConfigVersion.load(std::memory_order_acquire) == cfgVer &&
            st.cachedCustomPackGen.load(std::memory_order_acquire) == gen) {
            return static_cast<UiLanguage>(st.cachedEffectiveLang.load(std::memory_order_relaxed));
        }
    }
    return resolveActiveLanguageSnapshot().effectiveLang;
}

std::string UiI18n::getEffectiveLanguageTag() {
    return toCanonicalTag(getEffectiveLanguage());
}

void UiI18n::setConfiguredLanguage(std::string_view rawSetting) {
    auto& st = state();
    const bool isCustom = isCustomLanguageSetting(rawSetting);
    const UiLanguage target = isCustom
        ? UiLanguage::EnUS
        : (isFollowSystemSetting(rawSetting) ? detectSystemLanguage() : parseLanguageTag(rawSetting));
    // 切换语言时先立即释放旧语种词典与旧自定义覆盖层，严禁预加载；新语种仅在首次原生 UI 翻译时按需懒加载单一 JSON
    std::unique_lock<std::shared_mutex> wlock(st.mutex);
    invalidateActiveCustomLocked(st);
    const std::size_t keepIdx = (isCustom || target == UiLanguage::ZhCN || target == UiLanguage::EnUS)
        ? st.catalogs.size()
        : static_cast<std::size_t>(target);
    evictOtherCatalogsLocked(st, keepIdx);
}

void UiI18n::reloadCurrentCatalog() {
    reloadCustomPacks();
    const UiLanguage lang = getEffectiveLanguage();
    auto& st = state();
    if (lang == UiLanguage::ZhCN || lang == UiLanguage::EnUS) {
        std::unique_lock<std::shared_mutex> wlock(st.mutex);
        evictOtherCatalogsLocked(st, st.catalogs.size());
        return;
    }
    const std::size_t idx = static_cast<std::size_t>(lang);
    std::filesystem::path testDir;
    {
        std::shared_lock<std::shared_mutex> rlock(st.mutex);
        testDir = st.testCatalogDir;
    }
    auto loaded = loadCatalogFromDisk(lang, testDir);
    std::unique_lock<std::shared_mutex> wlock(st.mutex);
    evictOtherCatalogsLocked(st, idx);
    st.catalogs[idx] = std::move(loaded);
}

std::string UiI18n::getActiveCustomPackId() {
    const auto snap = resolveActiveLanguageSnapshot();
    return snap.hasCustomPack ? snap.meta.id : std::string{};
}

std::optional<CustomLanguagePackMeta> UiI18n::getActiveCustomPackMeta() {
    const auto snap = resolveActiveLanguageSnapshot();
    if (!snap.hasCustomPack) {
        return std::nullopt;
    }
    return snap.meta;
}

std::string UiI18n::resolveBaseLanguageTagForSetting(std::string_view rawSetting) {
    if (isFollowSystemSetting(rawSetting)) {
        return toCanonicalTag(detectSystemLanguage());
    }
    const std::string extId = extractCustomPackId(rawSetting);
    if (!extId.empty()) {
        const auto packPath = resolveCustomPackFilePath(extId);
        CustomLanguagePackMeta meta;
        bool isOfficial = false;
        std::string officialTag;
        if (!packPath.empty() && loadPackMetaFromFile(packPath, meta, isOfficial, officialTag)) {
            return toCanonicalTag(parseLanguageTag(meta.baseLocale));
        }
        return "en-US";
    }
    return toCanonicalTag(parseLanguageTag(rawSetting));
}

void UiI18n::reloadCustomPacks() {
    auto& st = state();
    std::unique_lock<std::shared_mutex> wlock(st.mutex);
    invalidateActiveCustomLocked(st);
}

std::vector<CustomLanguagePackSummary> UiI18n::listCustomLanguagePacks() {
    std::vector<CustomLanguagePackSummary> packs;
    const auto customDir = getCustomLanguagePackDirectory();
    if (customDir.empty()) {
        return packs;
    }
    std::error_code ec;
    if (!std::filesystem::is_directory(customDir, ec) || ec) {
        return packs;
    }

    constexpr std::wstring_view kSuffix = L".t3klang.json";
    for (const auto& entry : std::filesystem::directory_iterator(
             customDir, std::filesystem::directory_options::skip_permission_denied, ec)) {
        if (ec) break;
        const auto& p = entry.path();
        const std::wstring fname = p.filename().wstring();
        if (fname.size() <= kSuffix.size()) continue;
        const std::wstring_view tail(fname.data() + fname.size() - kSuffix.size(), kSuffix.size());
        if (!equalsIgnoreCaseAscii(tail, kSuffix)) continue;

        std::string raw;
        uint64_t fileSize = 0;
        int64_t modifiedUnix = 0;
        if (!readBoundedCustomPackFile(p, raw, &fileSize, &modifiedUnix)) {
            continue;
        }
        const std::string_view stripped = stripOptionalUtf8Bom(raw);
        if (!isValidUtf8(stripped)) {
            continue;
        }
        const auto doc = nlohmann::json::parse(stripped.begin(), stripped.end(), nullptr, false);
        if (doc.is_discarded()) {
            continue;
        }

        CustomLanguagePackSummary summary{};
        if (!parseMetaFromPackJson(doc, summary.meta, summary.isOfficialOverride, summary.officialTag)) {
            continue;
        }
        summary.filePath = WinUtils::pathToUtf8(p);
        summary.fileSizeBytes = fileSize;
        summary.modifiedUnix = modifiedUnix;
        if (doc.contains("ui") && doc["ui"].is_object()) {
            summary.uiEntryCount = countUiLeafStringsRecursive(doc["ui"]);
        }
        if (doc.contains("native") && doc["native"].is_object()) {
            std::size_t nativeCount = 0;
            for (auto it = doc["native"].begin(); it != doc["native"].end(); ++it) {
                if (it.value().is_string() && !it.value().get_ref<const std::string&>().empty()) {
                    ++nativeCount;
                }
            }
            summary.nativeEntryCount = nativeCount;
        }
        packs.push_back(std::move(summary));
    }

    std::sort(packs.begin(), packs.end(), [](const CustomLanguagePackSummary& a, const CustomLanguagePackSummary& b) {
        if (a.isOfficialOverride != b.isOfficialOverride) {
            return a.isOfficialOverride && !b.isOfficialOverride;
        }
        return toLowerAscii(a.meta.id) < toLowerAscii(b.meta.id);
    });
    return packs;
}

bool UiI18n::loadCustomLanguagePackUiPayload(
    std::string_view id,
    CustomLanguagePackMeta& outMeta,
    std::string& outUiJson,
    bool& outIsOfficialOverride,
    std::string& outOfficialTag) {
    outMeta = CustomLanguagePackMeta{};
    outUiJson = "{}";
    outIsOfficialOverride = false;
    outOfficialTag.clear();

    const auto packPath = resolveCustomPackFilePath(id);
    if (packPath.empty()) {
        return false;
    }
    std::string raw;
    if (!readBoundedCustomPackFile(packPath, raw)) {
        return false;
    }
    const std::string_view stripped = stripOptionalUtf8Bom(raw);
    if (!isValidUtf8(stripped)) {
        return false;
    }
    const auto doc = nlohmann::json::parse(stripped.begin(), stripped.end(), nullptr, false);
    if (doc.is_discarded()) {
        return false;
    }
    if (!parseMetaFromPackJson(doc, outMeta, outIsOfficialOverride, outOfficialTag)) {
        return false;
    }
    if (doc.contains("ui") && doc["ui"].is_object()) {
        outUiJson = doc["ui"].dump(-1, ' ', false, nlohmann::json::error_handler_t::replace);
    } else {
        outUiJson = "{}";
    }
    return true;
}

std::map<std::string, std::string> UiI18n::loadCustomPackNativeEntries(std::string_view id) {
    std::map<std::string, std::string> out;
    const auto packPath = resolveCustomPackFilePath(id);
    if (packPath.empty()) {
        return out;
    }
    std::string raw;
    if (!readBoundedCustomPackFile(packPath, raw)) {
        return out;
    }
    const std::string_view stripped = stripOptionalUtf8Bom(raw);
    if (!isValidUtf8(stripped)) {
        return out;
    }
    const auto doc = nlohmann::json::parse(stripped.begin(), stripped.end(), nullptr, false);
    if (doc.is_discarded() || !doc.is_object() ||
        !doc.contains("native") || !doc["native"].is_object()) {
        return out;
    }
    for (auto it = doc["native"].begin(); it != doc["native"].end(); ++it) {
        if (!it.value().is_string()) continue;
        const std::string& val = it.value().get_ref<const std::string&>();
        if (!it.key().empty() && !val.empty()) {
            out[it.key()] = val;
        }
    }
    return out;
}

bool UiI18n::isUntranslatedIdentityNativeOverlayEntry(
    UiLanguage targetLang,
    std::string_view key,
    std::string_view value,
    std::string_view builtInZh,
    std::string_view builtInEn) noexcept {
    if (targetLang == UiLanguage::EnUS || value.empty()) {
        return false;
    }
    if (!isPureAsciiWithLetter(value)) {
        return false;
    }
    const std::size_t sep = key.find("||");
    const std::string_view keyEn = (sep != std::string_view::npos) ? key.substr(sep + 2) : key;
    const bool matchesEnglishKey = (value == key) || (value == keyEn) ||
                                   (!builtInEn.empty() && value == builtInEn);
    if (!matchesEnglishKey) {
        return false;
    }
    // 中英文原本完全同形的专有名词（如 "MP4 (HEVC)" / "OCR" / "PDF" / "DPI"）不视为英文原键毒化
    if (!builtInZh.empty() && !builtInEn.empty() && builtInZh == builtInEn) {
        return false;
    }
    return true;
}

std::map<std::string, std::string> UiI18n::loadNativeEntriesForExport(UiLanguage baseLang) {
    std::map<std::string, std::string> out;
    std::filesystem::path testDir;
    {
        auto& st = state();
        std::shared_lock<std::shared_mutex> rlock(st.mutex);
        testDir = st.testCatalogDir;
    }

    auto loadDirectCatalogJson = [&](const std::filesystem::path& path) -> bool {
        if (path.empty()) return false;
        try {
            std::ifstream ifs(path, std::ios::binary);
            if (!ifs.is_open()) return false;
            const auto parsed = nlohmann::json::parse(ifs, nullptr, false, true);
            if (parsed.is_discarded() || !parsed.is_object()) return false;
            for (auto it = parsed.begin(); it != parsed.end(); ++it) {
                if (!it.value().is_string()) continue;
                const std::string& key = it.key();
                const std::string& val = it.value().get_ref<const std::string&>();
                if (!key.empty() && !val.empty()) {
                    out.emplace(key, val);
                }
            }
            return !out.empty();
        } catch (...) {
            out.clear();
            return false;
        }
    };

    // 1. zh-CN 优先直接读取官方简体中文真值原生词典 resources/locales/native/zh-CN.json
    if (baseLang == UiLanguage::ZhCN) {
        if (loadDirectCatalogJson(resolveCatalogFilePath("zh-CN", testDir))) {
            return out;
        }
        // 极端缺失 zh-CN.json 时的安全回退：借用 zh-TW.json 键集，但绝不把纯英文原键作为中文覆盖值写出
        const auto fallbackPath = resolveCatalogFilePath("zh-TW", testDir);
        if (fallbackPath.empty()) {
            return out;
        }
        try {
            std::ifstream ifs(fallbackPath, std::ios::binary);
            if (!ifs.is_open()) return out;
            const auto parsed = nlohmann::json::parse(ifs, nullptr, false, true);
            if (parsed.is_discarded() || !parsed.is_object()) return out;
            for (auto it = parsed.begin(); it != parsed.end(); ++it) {
                if (!it.value().is_string()) continue;
                const std::string& key = it.key();
                if (key.empty()) continue;
                const std::size_t sep = key.find("||");
                if (sep != std::string::npos) {
                    const std::string zhLeft = key.substr(0, sep);
                    if (!zhLeft.empty()) {
                        out.emplace(key, zhLeft);
                    }
                } else if (!isPureAsciiWithLetter(key)) {
                    // 仅保留非英文占位键（如纯数字比例 "1:1" 或含汉字原键），彻底杜绝 "Inpaint": "Inpaint" 毒化导出
                    out.emplace(key, key);
                }
            }
        } catch (...) {
        }
        return out;
    }

    // 2. en-US 借用完整标准键集（优先 zh-TW.json，缺失回退 zh-CN.json）还原每条英文真值
    if (baseLang == UiLanguage::EnUS) {
        auto keySetPath = resolveCatalogFilePath("zh-TW", testDir);
        if (keySetPath.empty()) {
            keySetPath = resolveCatalogFilePath("zh-CN", testDir);
        }
        if (keySetPath.empty()) {
            return out;
        }
        try {
            std::ifstream ifs(keySetPath, std::ios::binary);
            if (!ifs.is_open()) return out;
            const auto parsed = nlohmann::json::parse(ifs, nullptr, false, true);
            if (parsed.is_discarded() || !parsed.is_object()) return out;
            for (auto it = parsed.begin(); it != parsed.end(); ++it) {
                if (!it.value().is_string()) continue;
                const std::string& key = it.key();
                if (key.empty()) continue;
                const std::size_t sep = key.find("||");
                out.emplace(key, (sep != std::string::npos) ? key.substr(sep + 2) : key);
            }
        } catch (...) {
        }
        return out;
    }

    // 3. 其余 14 个官方语种直接读取对应 <tag>.json 原生词典
    (void)loadDirectCatalogJson(resolveCatalogFilePath(toCanonicalTag(baseLang), testDir));
    return out;
}

CustomLanguagePackValidationResult UiI18n::validateCustomLanguagePackJson(std::string_view rawJson) {
    CustomLanguagePackValidationResult res{};
    if (rawJson.empty()) {
        res.errors.push_back("Language pack JSON is empty");
        return res;
    }
    if (rawJson.size() > kMaxCustomLanguagePackBytes) {
        res.errors.push_back("Language pack exceeds maximum size limit (10 MB)");
        return res;
    }
    const std::string_view stripped = stripOptionalUtf8Bom(rawJson);
    if (!isValidUtf8(stripped)) {
        res.errors.push_back("Invalid UTF-8 encoding");
        return res;
    }

    const auto doc = nlohmann::json::parse(stripped.begin(), stripped.end(), nullptr, false);
    if (doc.is_discarded() || !doc.is_object()) {
        res.errors.push_back("Invalid JSON syntax or root is not an object");
        return res;
    }

    parseMetaFromPackJson(doc, res.meta, res.isOfficialOverride, res.officialTag, &res.errors, &res.warnings);

    std::size_t emojiWarningCount = 0;

    if (doc.contains("ui") && !doc["ui"].is_null()) {
        if (!doc["ui"].is_object()) {
            res.errors.push_back("Field \"ui\" must be a JSON object");
        } else {
            validateUiTreeRecursive(doc["ui"], "", 0, res, emojiWarningCount);
        }
    }

    if (doc.contains("native") && !doc["native"].is_null()) {
        if (!doc["native"].is_object()) {
            res.errors.push_back("Field \"native\" must be a JSON object");
        } else {
            const auto& nativeObj = doc["native"];
            for (auto it = nativeObj.begin(); it != nativeObj.end(); ++it) {
                const std::string& key = it.key();
                if (!it.value().is_string()) {
                    res.errors.push_back("Invalid value type in native key \"" + key + "\" (must be string)");
                    continue;
                }
                const std::string& val = it.value().get_ref<const std::string&>();
                if (val.empty()) {
                    continue;
                }
                ++res.nativeEntryCount;

                const std::size_t sep = key.find("||");
                const std::string_view baseText = (sep != std::string::npos)
                    ? std::string_view(key).substr(sep + 2)
                    : std::string_view(key);

                const auto basePos = extractPositionalPlaceholders(baseText);
                const auto valPos = extractPositionalPlaceholders(val);
                if (basePos != valPos) {
                    res.errors.push_back("Positional placeholder mismatch in native key \"" + key + "\"");
                }

                bool baseUnsafeN = false;
                bool baseDanglingPct = false;
                bool valUnsafeN = false;
                bool valDanglingPct = false;
                const auto basePrintf = extractPrintfPlaceholders(baseText, baseUnsafeN, baseDanglingPct);
                const auto valPrintf = extractPrintfPlaceholders(val, valUnsafeN, valDanglingPct);
                if (valUnsafeN) {
                    res.errors.push_back("Unsafe %n format specifier in native key \"" + key + "\"");
                } else if (basePrintf != valPrintf) {
                    res.errors.push_back("Printf placeholder mismatch in native key \"" + key + "\"");
                } else if (!basePrintf.empty() && valDanglingPct) {
                    res.errors.push_back("Unescaped '%' character in printf native key \"" + key + "\"");
                }

                if (containsNativeUnicodeEmoji(val)) {
                    ++emojiWarningCount;
                    if (emojiWarningCount <= 8) {
                        res.warnings.push_back("Native Unicode Emoji detected in native key \"" + key + "\"");
                    }
                }
            }
        }
    }

    if (emojiWarningCount > 8) {
        res.warnings.push_back("Additional " + std::to_string(emojiWarningCount - 8) +
                               " entries also contain Native Unicode Emoji");
    }

    res.valid = res.errors.empty();
    return res;
}

std::wstring UiI18n::trW(std::wstring_view zh, std::wstring_view en) {
    auto& st = state();
    if (!st.hasTestOverrideFast.load(std::memory_order_acquire)) {
        const uint64_t cfgVer = ConfigManager::instance().version();
        const uint64_t gen = st.customPackGeneration.load(std::memory_order_acquire);
        if (cfgVer != 0 &&
            st.cachedConfigVersion.load(std::memory_order_acquire) == cfgVer &&
            st.cachedCustomPackGen.load(std::memory_order_acquire) == gen &&
            !st.cachedHasCustomPack.load(std::memory_order_acquire)) {
            const auto lang = static_cast<UiLanguage>(st.cachedEffectiveLang.load(std::memory_order_relaxed));
            if (lang == UiLanguage::ZhCN) return std::wstring(zh);
            if (lang == UiLanguage::EnUS) return std::wstring(en);
        }
    }

    const auto snap = resolveActiveLanguageSnapshot();
    std::string zhUtf8;
    std::string enUtf8;
    bool utf8Converted = false;
    auto ensureUtf8 = [&]() {
        if (!utf8Converted) {
            enUtf8 = WinUtils::wstringToUtf8(std::wstring(en));
            if (!zh.empty()) {
                zhUtf8 = WinUtils::wstringToUtf8(std::wstring(zh));
            }
            utf8Converted = true;
        }
    };

    if (snap.hasCustomPack) {
        const auto overlay = getOrLoadActiveCustomNativeOverlay(snap);
        if (overlay && overlay->loaded) {
            ensureUtf8();
            if (const auto* hit = lookupCustomOverlayEntry(overlay, snap.effectiveLang, zhUtf8, enUtf8)) {
                return hit->wide;
            }
        }
    }

    if (snap.effectiveLang == UiLanguage::ZhCN) {
        return std::wstring(zh);
    }
    if (snap.effectiveLang == UiLanguage::EnUS) {
        return std::wstring(en);
    }

    const auto cat = getOrLoadCatalog(snap.effectiveLang);
    if (cat && cat->loaded) {
        ensureUtf8();
        if (const auto* hit = lookupEntryInCatalog(cat, zhUtf8, enUtf8)) {
            return hit->wide;
        }
    }
    return std::wstring(en);
}

const wchar_t* UiI18n::trWCstr(const wchar_t* zh, const wchar_t* en) noexcept {
    const wchar_t* safeZh = zh ? zh : L"";
    const wchar_t* safeEn = en ? en : L"";
    try {
        auto& st = state();
        if (!st.hasTestOverrideFast.load(std::memory_order_acquire)) {
            const uint64_t cfgVer = ConfigManager::instance().version();
            const uint64_t gen = st.customPackGeneration.load(std::memory_order_acquire);
            if (cfgVer != 0 &&
                st.cachedConfigVersion.load(std::memory_order_acquire) == cfgVer &&
                st.cachedCustomPackGen.load(std::memory_order_acquire) == gen &&
                !st.cachedHasCustomPack.load(std::memory_order_acquire)) {
                const auto lang = static_cast<UiLanguage>(st.cachedEffectiveLang.load(std::memory_order_relaxed));
                if (lang == UiLanguage::ZhCN) return safeZh;
                if (lang == UiLanguage::EnUS) return safeEn;
            }
        }

        const auto snap = resolveActiveLanguageSnapshot();
        std::string zhUtf8;
        std::string enUtf8;
        bool utf8Converted = false;
        auto ensureUtf8 = [&]() {
            if (!utf8Converted) {
                enUtf8 = WinUtils::wstringToUtf8(safeEn);
                if (*safeZh != L'\0') {
                    zhUtf8 = WinUtils::wstringToUtf8(safeZh);
                }
                utf8Converted = true;
            }
        };

        if (snap.hasCustomPack) {
            const auto overlay = getOrLoadActiveCustomNativeOverlay(snap);
            if (overlay && overlay->loaded) {
                ensureUtf8();
                if (const auto* hit = lookupCustomOverlayEntry(overlay, snap.effectiveLang, zhUtf8, enUtf8)) {
                    return internWideCstr(hit->wide);
                }
            }
        }

        if (snap.effectiveLang == UiLanguage::ZhCN) {
            return safeZh;
        }
        if (snap.effectiveLang == UiLanguage::EnUS) {
            return safeEn;
        }

        const auto cat = getOrLoadCatalog(snap.effectiveLang);
        if (cat && cat->loaded) {
            ensureUtf8();
            if (const auto* hit = lookupEntryInCatalog(cat, zhUtf8, enUtf8)) {
                return internWideCstr(hit->wide);
            }
        }
    } catch (...) {
    }
    return safeEn;
}

std::string UiI18n::trUtf8(std::string_view zh, std::string_view en) {
    auto& st = state();
    if (!st.hasTestOverrideFast.load(std::memory_order_acquire)) {
        const uint64_t cfgVer = ConfigManager::instance().version();
        const uint64_t gen = st.customPackGeneration.load(std::memory_order_acquire);
        if (cfgVer != 0 &&
            st.cachedConfigVersion.load(std::memory_order_acquire) == cfgVer &&
            st.cachedCustomPackGen.load(std::memory_order_acquire) == gen &&
            !st.cachedHasCustomPack.load(std::memory_order_acquire)) {
            const auto lang = static_cast<UiLanguage>(st.cachedEffectiveLang.load(std::memory_order_relaxed));
            if (lang == UiLanguage::ZhCN) return std::string(zh);
            if (lang == UiLanguage::EnUS) return std::string(en);
        }
    }

    const auto snap = resolveActiveLanguageSnapshot();
    if (snap.hasCustomPack) {
        const auto overlay = getOrLoadActiveCustomNativeOverlay(snap);
        if (const auto* hit = lookupCustomOverlayEntry(overlay, snap.effectiveLang, zh, en)) {
            return hit->utf8;
        }
    }

    if (snap.effectiveLang == UiLanguage::ZhCN) {
        return std::string(zh);
    }
    if (snap.effectiveLang == UiLanguage::EnUS) {
        return std::string(en);
    }

    const auto cat = getOrLoadCatalog(snap.effectiveLang);
    if (const auto* hit = lookupEntryInCatalog(cat, zh, en)) {
        return hit->utf8;
    }
    return std::string(en);
}

const char* UiI18n::trUtf8Cstr(const char* zh, const char* en) noexcept {
    const char* safeZh = zh ? zh : "";
    const char* safeEn = en ? en : "";
    try {
        auto& st = state();
        if (!st.hasTestOverrideFast.load(std::memory_order_acquire)) {
            const uint64_t cfgVer = ConfigManager::instance().version();
            const uint64_t gen = st.customPackGeneration.load(std::memory_order_acquire);
            if (cfgVer != 0 &&
                st.cachedConfigVersion.load(std::memory_order_acquire) == cfgVer &&
                st.cachedCustomPackGen.load(std::memory_order_acquire) == gen &&
                !st.cachedHasCustomPack.load(std::memory_order_acquire)) {
                const auto lang = static_cast<UiLanguage>(st.cachedEffectiveLang.load(std::memory_order_relaxed));
                if (lang == UiLanguage::ZhCN) return safeZh;
                if (lang == UiLanguage::EnUS) return safeEn;
            }
        }

        const auto snap = resolveActiveLanguageSnapshot();
        if (snap.hasCustomPack) {
            const auto overlay = getOrLoadActiveCustomNativeOverlay(snap);
            if (const auto* hit = lookupCustomOverlayEntry(overlay, snap.effectiveLang, safeZh, safeEn)) {
                return internUtf8Cstr(hit->utf8);
            }
        }

        if (snap.effectiveLang == UiLanguage::ZhCN) {
            return safeZh;
        }
        if (snap.effectiveLang == UiLanguage::EnUS) {
            return safeEn;
        }

        const auto cat = getOrLoadCatalog(snap.effectiveLang);
        if (const auto* hit = lookupEntryInCatalog(cat, safeZh, safeEn)) {
            return internUtf8Cstr(hit->utf8);
        }
    } catch (...) {
    }
    return safeEn;
}

const wchar_t* UiI18n::trWCstrFor(bool preferZhWhenDefault, const wchar_t* zh, const wchar_t* en) noexcept {
    const wchar_t* safeZh = zh ? zh : L"";
    const wchar_t* safeEn = en ? en : L"";
    try {
        const auto snap = resolveActiveLanguageSnapshot();
        if (snap.hasCustomPack) {
            const auto overlay = getOrLoadActiveCustomNativeOverlay(snap);
            if (overlay && overlay->loaded) {
                const std::string enUtf8 = WinUtils::wstringToUtf8(safeEn);
                const std::string zhUtf8 = (*safeZh != L'\0') ? WinUtils::wstringToUtf8(safeZh) : std::string{};
                if (const auto* hit = lookupCustomOverlayEntry(overlay, snap.effectiveLang, zhUtf8, enUtf8)) {
                    return internWideCstr(hit->wide);
                }
            }
        }
        if (snap.effectiveLang == UiLanguage::ZhCN || snap.effectiveLang == UiLanguage::EnUS) {
            return preferZhWhenDefault ? safeZh : safeEn;
        }
        return trWCstr(safeZh, safeEn);
    } catch (...) {
    }
    return preferZhWhenDefault ? safeZh : safeEn;
}

const char* UiI18n::trUtf8CstrFor(bool preferZhWhenDefault, const char* zh, const char* en) noexcept {
    const char* safeZh = zh ? zh : "";
    const char* safeEn = en ? en : "";
    try {
        const auto snap = resolveActiveLanguageSnapshot();
        if (snap.hasCustomPack) {
            const auto overlay = getOrLoadActiveCustomNativeOverlay(snap);
            if (const auto* hit = lookupCustomOverlayEntry(overlay, snap.effectiveLang, safeZh, safeEn)) {
                return internUtf8Cstr(hit->utf8);
            }
        }
        if (snap.effectiveLang == UiLanguage::ZhCN || snap.effectiveLang == UiLanguage::EnUS) {
            return preferZhWhenDefault ? safeZh : safeEn;
        }
        return trUtf8Cstr(safeZh, safeEn);
    } catch (...) {
    }
    return preferZhWhenDefault ? safeZh : safeEn;
}

std::wstring UiI18n::trFmtW(std::wstring_view zhFmt, std::wstring_view enFmt,
                            std::initializer_list<std::wstring_view> args) {
    std::wstring result = trW(zhFmt, enFmt);
    std::size_t idx = 0;
    for (std::wstring_view arg : args) {
        const std::wstring token = L"{" + std::to_wstring(idx) + L"}";
        std::size_t pos = 0;
        while ((pos = result.find(token, pos)) != std::wstring::npos) {
            result.replace(pos, token.size(), arg);
            pos += arg.size();
        }
        ++idx;
    }
    return result;
}

std::string UiI18n::trFmtUtf8(std::string_view zhFmt, std::string_view enFmt,
                              std::initializer_list<std::string_view> args) {
    std::string result = trUtf8(zhFmt, enFmt);
    std::size_t idx = 0;
    for (std::string_view arg : args) {
        const std::string token = "{" + std::to_string(idx) + "}";
        std::size_t pos = 0;
        while ((pos = result.find(token, pos)) != std::string::npos) {
            result.replace(pos, token.size(), arg);
            pos += arg.size();
        }
        ++idx;
    }
    return result;
}

void UiI18n::setLanguageOverrideForTest(std::string_view rawSetting) {
    auto& st = state();
    std::unique_lock<std::shared_mutex> wlock(st.mutex);
    invalidateActiveCustomLocked(st);
    if (rawSetting.empty()) {
        st.hasTestOverride = false;
        st.hasTestOverrideFast.store(false, std::memory_order_release);
        st.testOverrideLang.clear();
    } else {
        st.hasTestOverride = true;
        st.testOverrideLang = std::string(rawSetting);
        st.hasTestOverrideFast.store(true, std::memory_order_release);
        const bool isCustom = isCustomLanguageSetting(rawSetting);
        const UiLanguage target = isCustom
            ? UiLanguage::EnUS
            : (isFollowSystemSetting(rawSetting) ? detectSystemLanguage() : parseLanguageTag(rawSetting));
        const std::size_t keepIdx = (isCustom || target == UiLanguage::ZhCN || target == UiLanguage::EnUS)
            ? st.catalogs.size()
            : static_cast<std::size_t>(target);
        evictOtherCatalogsLocked(st, keepIdx);
    }
}

void UiI18n::setCatalogDirectoryForTest(const std::filesystem::path& dir) {
    auto& st = state();
    std::unique_lock<std::shared_mutex> wlock(st.mutex);
    st.testCatalogDir = dir;
    evictOtherCatalogsLocked(st, st.catalogs.size());
}

std::size_t UiI18n::getLoadedEntryCount(UiLanguage lang) {
    const auto cat = getOrLoadCatalog(lang);
    return cat ? cat->entries.size() : 0;
}

bool UiI18n::isCatalogLoadedForTest(UiLanguage lang) noexcept {
    if (lang == UiLanguage::ZhCN || lang == UiLanguage::EnUS) {
        return false;
    }
    const std::size_t idx = static_cast<std::size_t>(lang);
    auto& st = state();
    if (idx >= st.catalogs.size()) return false;
    std::shared_lock<std::shared_mutex> rlock(st.mutex);
    return st.catalogs[idx] != nullptr && st.catalogs[idx]->loaded;
}

bool UiI18n::isCustomNativeOverlayLoadedForTest() noexcept {
    auto& st = state();
    std::shared_lock<std::shared_mutex> rlock(st.mutex);
    return st.activeCustom.nativeOverlay != nullptr && st.activeCustom.nativeOverlay->loaded;
}

void UiI18n::resetCatalogCacheForTest() {
    auto& st = state();
    std::unique_lock<std::shared_mutex> wlock(st.mutex);
    evictOtherCatalogsLocked(st, st.catalogs.size());
    invalidateActiveCustomLocked(st);
}

std::wstring trW(std::wstring_view zh, std::wstring_view en) {
    return UiI18n::trW(zh, en);
}

const wchar_t* trWCstr(const wchar_t* zh, const wchar_t* en) noexcept {
    return UiI18n::trWCstr(zh, en);
}

std::string trUtf8(std::string_view zh, std::string_view en) {
    return UiI18n::trUtf8(zh, en);
}

const char* trUtf8Cstr(const char* zh, const char* en) noexcept {
    return UiI18n::trUtf8Cstr(zh, en);
}

const wchar_t* trWCstrFor(bool preferZhWhenDefault, const wchar_t* zh, const wchar_t* en) noexcept {
    return UiI18n::trWCstrFor(preferZhWhenDefault, zh, en);
}

const char* trUtf8CstrFor(bool preferZhWhenDefault, const char* zh, const char* en) noexcept {
    return UiI18n::trUtf8CstrFor(preferZhWhenDefault, zh, en);
}

std::wstring trFmtW(std::wstring_view zhFmt, std::wstring_view enFmt,
                    std::initializer_list<std::wstring_view> args) {
    return UiI18n::trFmtW(zhFmt, enFmt, args);
}

std::string trFmtUtf8(std::string_view zhFmt, std::string_view enFmt,
                      std::initializer_list<std::string_view> args) {
    return UiI18n::trFmtUtf8(zhFmt, enFmt, args);
}

}  // namespace tools3000::core
