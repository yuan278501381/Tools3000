#pragma once

#include <cstdint>
#include <cwctype>
#include <functional>
#include <string>
#include <string_view>
#include <unordered_set>
#include <vector>

namespace tools3000::service::content {

using CancellationCheck = std::function<bool()>;

// Windows 10/11 云占位文件（OneDrive 按需文件 / iCloud / 企业网盘）属性掩码：
// 全文搜索必须零水合跳过，严禁触发云端强制回源下载导致卡死。
constexpr uint32_t kCloudPlaceholderFileAttributes =
    0x00001000u /* FILE_ATTRIBUTE_OFFLINE */ |
    0x00040000u /* FILE_ATTRIBUTE_RECALL_ON_OPEN */ |
    0x00400000u /* FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS */;

inline bool isCloudPlaceholderAttributes(uint32_t attrs) noexcept {
    return (attrs & kCloudPlaceholderFileAttributes) != 0;
}

// 快慢双车道判定 SSOT：重型二进制/压缩/COM IFilter 文档走 Heavy-Lane 独立配额，
// 防止少数大 PDF/DOCX/XLSX/DOC 堵死全部工作线程而拖垮纯文本/代码/SQL 的毫秒级扫描。
inline bool isHeavyContentExtension(std::wstring_view rawExt) noexcept {
    while (!rawExt.empty() && rawExt.front() == L'.') {
        rawExt.remove_prefix(1);
    }
    if (rawExt.empty() || rawExt.size() > 8) return false;
    wchar_t buf[8];
    for (size_t i = 0; i < rawExt.size(); ++i) {
        wchar_t ch = rawExt[i];
        if (ch >= L'A' && ch <= L'Z') ch = static_cast<wchar_t>(ch - L'A' + L'a');
        buf[i] = ch;
    }
    const std::wstring_view ext(buf, rawExt.size());
    return ext == L"pdf" ||
           ext == L"doc" || ext == L"dot" || ext == L"docx" || ext == L"docm" || ext == L"dotx" ||
           ext == L"xls" || ext == L"xlt" || ext == L"xlsx" || ext == L"xlsm" || ext == L"xlsb" || ext == L"xltx" ||
           ext == L"ppt" || ext == L"pot" || ext == L"pptx" || ext == L"pptm" || ext == L"potx" ||
           ext == L"wps" || ext == L"wpt" || ext == L"et" || ext == L"ett" || ext == L"dps" || ext == L"dpt" ||
           ext == L"odt" || ext == L"ods" || ext == L"odp" || ext == L"rtf" || ext == L"epub" ||
           ext == L"msg" || ext == L"chm" || ext == L"one" || ext == L"ofd" || ext == L"xps" ||
           ext == L"psd" || ext == L"psb" || ext == L"ai" || ext == L"dxf";
}

struct TransparentWStringHash {
    using is_transparent = void;

    size_t operator()(std::wstring_view sv) const noexcept {
        return std::hash<std::wstring_view>{}(sv);
    }

    size_t operator()(const std::wstring& s) const noexcept {
        return std::hash<std::wstring_view>{}(s);
    }
};

struct AllowedExtensionSnapshot {
    std::unordered_set<std::wstring, TransparentWStringHash, std::equal_to<>> extensions;
    size_t maxExtLength = 0;

    void insertNormalized(std::wstring normExt) {
        if (normExt.empty()) return;
        if (normExt.size() > maxExtLength) {
            maxExtLength = normExt.size();
        }
        extensions.insert(std::move(normExt));
    }

    bool contains(std::wstring_view rawExt) const noexcept {
        if (rawExt.empty() || maxExtLength == 0) return false;
        while (!rawExt.empty() && rawExt.front() == L'.') {
            rawExt.remove_prefix(1);
        }
        if (rawExt.empty() || rawExt.size() > 32) return false;
        wchar_t lowerBuf[32];
        size_t outLen = 0;
        for (wchar_t ch : rawExt) {
            if (!std::iswspace(ch)) {
                if (outLen >= maxExtLength) return false;
                lowerBuf[outLen++] = static_cast<wchar_t>(std::towlower(ch));
            }
        }
        if (outLen == 0) return false;
        return extensions.find(std::wstring_view(lowerBuf, outLen)) != extensions.end();
    }
};

struct ContentSnippet {
    uint32_t lineNumber = 0;
    std::wstring lineContent;
    uint32_t matchOffset = 0;
    uint32_t matchLength = 0;
};

struct ContentFormatFilter {
    std::unordered_set<std::wstring> customExts;
    std::unordered_set<std::wstring> disabledExts;

    static std::wstring normalizeExt(std::wstring_view ext) {
        std::wstring lower;
        lower.reserve(ext.size());
        for (wchar_t ch : ext) {
            if (ch != L'.' && !std::iswspace(ch)) {
                lower.push_back(static_cast<wchar_t>(std::towlower(ch)));
            }
        }
        return lower;
    }

    static ContentFormatFilter fromLists(
        const std::vector<std::wstring>& customList,
        const std::vector<std::wstring>& disabledList
    ) {
        ContentFormatFilter filter;
        for (const auto& item : customList) {
            std::wstring norm = normalizeExt(item);
            if (!norm.empty()) filter.customExts.insert(std::move(norm));
        }
        for (const auto& item : disabledList) {
            std::wstring norm = normalizeExt(item);
            if (!norm.empty()) filter.disabledExts.insert(std::move(norm));
        }
        return filter;
    }
};

class IContentExtractor {
public:
    virtual ~IContentExtractor() = default;

    virtual bool canHandle(std::wstring_view extension) const = 0;

    virtual void appendSupportedExtensions(std::unordered_set<std::wstring>& /*out*/) const {}

    virtual bool searchContent(
        const std::wstring& filePath,
        std::wstring_view queryPattern,
        bool caseSensitive,
        std::vector<ContentSnippet>& outSnippets,
        size_t maxSnippetsPerFile = 3
    ) = 0;

    virtual bool searchContentTerms(
        const std::wstring& filePath,
        const std::vector<std::wstring>& queryTerms,
        bool caseSensitive,
        std::vector<ContentSnippet>& outSnippets,
        size_t maxSnippetsPerFile = 3,
        const CancellationCheck& isCancelled = {}
    ) {
        if (isCancelled && isCancelled()) return false;
        std::wstring joined;
        for (const auto& term : queryTerms) {
            if (term.empty()) continue;
            if (!joined.empty()) joined.push_back(L' ');
            joined += term;
        }
        if (joined.empty()) return false;
        return searchContent(filePath, joined, caseSensitive, outSnippets, maxSnippetsPerFile);
    }
};

} // namespace tools3000::service::content
