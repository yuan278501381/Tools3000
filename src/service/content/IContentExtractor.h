#pragma once

#include "../../common/SafePathProbe.h"

#include <array>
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
// 直接复用 common/SafePathProbe.h 单一事实源，全文搜索必须零水合跳过，严禁触发云端强制回源下载导致卡死。
constexpr uint32_t kCloudPlaceholderFileAttributes =
    static_cast<uint32_t>(tools3000::common::safe_path::kCloudPlaceholderAttrMask);

inline bool isCloudPlaceholderAttributes(uint32_t attrs) noexcept {
    return tools3000::common::safe_path::isCloudPlaceholderAttributes(static_cast<DWORD>(attrs));
}

// ── 扩展名分类单一事实源（SSOT）───────────────────────────────────────────────
// 所有交由 WindowsIFilterExtractor 处理的扩展名均在此唯一登记；
// `isHighRiskComIFilterExtension` 与 `isHeavyContentExtension` 由下方真值表组合推导，
// 结构性保证任何 COM IFilter 扩展名绝不会漏出 HeavyFormatBulkhead 舱壁与慢车道保护。
// 注：`.eml` 已解绑 COM IFilter，统一由纯内存安全的 `PlainTextExtractor` 处理。
inline constexpr std::array<std::wstring_view, 15> kWindowsIFilterExtensions = {
    L"doc", L"dot",
    L"xls", L"xlt",
    L"ppt", L"pot",
    L"wps", L"wpt",
    L"et",  L"ett",
    L"dps", L"dpt",
    L"msg", L"chm", L"one"
};

// 额外归入高危重型调度档位的二进制/富文本老文档扩展名（由纯内存或特殊解码器承接，但按重型调度保护快车道）
inline constexpr std::array<std::wstring_view, 2> kExtraHighRiskHeavyExtensions = {
    L"xlsb", L"rtf"
};

// 纯内存 ZipXml 流式可高频取消的现代文档扩展名真值表
inline constexpr std::array<std::wstring_view, 14> kPureMemoryZipXmlExtensions = {
    L"docx", L"docm", L"dotx",
    L"xlsx", L"xlsm", L"xltx",
    L"pptx", L"pptm", L"potx",
    L"odt",  L"ods",  L"odp",
    L"epub", L"xmind"
};

// 其余重型二进制/矢量/版式文档扩展名真值表
inline constexpr std::array<std::wstring_view, 8> kOtherHeavyContentExtensions = {
    L"pdf", L"ofd", L"xps",
    L"psd", L"psb", L"ai", L"dxf", L"cdr"
};

template <size_t N>
[[nodiscard]] inline bool matchesLowerAsciiExtensionTable(
    std::wstring_view rawExt,
    const std::array<std::wstring_view, N>& table) noexcept {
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
    for (const std::wstring_view candidate : table) {
        if (ext == candidate) return true;
    }
    return false;
}

/// 判定是否为 WindowsIFilterExtractor 直接承接的扩展名（唯一事实源）
[[nodiscard]] inline bool isWindowsIFilterExtension(std::wstring_view rawExt) noexcept {
    return matchesLowerAsciiExtensionTable(rawExt, kWindowsIFilterExtensions);
}

/// 判定是否为高风险 COM IFilter / 旧版二进制 OLE2 / 易长尾阻塞格式（严格超集于 kWindowsIFilterExtensions）
[[nodiscard]] inline bool isHighRiskComIFilterExtension(std::wstring_view rawExt) noexcept {
    return isWindowsIFilterExtension(rawExt) ||
           matchesLowerAsciiExtensionTable(rawExt, kExtraHighRiskHeavyExtensions);
}

/// 判定是否为纯内存 ZipXml 可流式高频取消的现代文档扩展名
[[nodiscard]] inline bool isPureMemoryZipXmlExtension(std::wstring_view rawExt) noexcept {
    return matchesLowerAsciiExtensionTable(rawExt, kPureMemoryZipXmlExtensions);
}

// 快慢双车道判定 SSOT：重型二进制/压缩/COM IFilter 文档走 Heavy-Lane 独立配额，
// 防止少数大 PDF/DOCX/XLSX/DOC 堵死全部工作线程而拖垮纯文本/代码/SQL 的毫秒级扫描。
[[nodiscard]] inline bool isHeavyContentExtension(std::wstring_view rawExt) noexcept {
    return isHighRiskComIFilterExtension(rawExt) ||
           isPureMemoryZipXmlExtension(rawExt) ||
           matchesLowerAsciiExtensionTable(rawExt, kOtherHeavyContentExtensions);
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
