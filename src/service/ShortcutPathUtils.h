#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ShortcutPathUtils.h — 零分配快捷方式扩展名判定与非目录记录过滤纯工具 (SSOT)
// ─────────────────────────────────────────────────────────────────────────────

#include "FileIndexStore.h"
#include "MftParser.h"

#include <string_view>

namespace tools3000::service {

inline bool endsWithAsciiNoCaseNarrow(std::string_view sv, std::string_view suffixLower) noexcept {
    if (sv.size() <= suffixLower.size()) return false;
    const size_t off = sv.size() - suffixLower.size();
    for (size_t i = 0; i < suffixLower.size(); ++i) {
        char ch = sv[off + i];
        if (ch >= 'A' && ch <= 'Z') ch = static_cast<char>(ch - 'A' + 'a');
        if (ch != suffixLower[i]) return false;
    }
    return true;
}

inline bool endsWithAsciiNoCaseWide(std::wstring_view sv, std::wstring_view suffixLower) noexcept {
    if (sv.size() <= suffixLower.size()) return false;
    const size_t off = sv.size() - suffixLower.size();
    for (size_t i = 0; i < suffixLower.size(); ++i) {
        wchar_t ch = sv[off + i];
        if (ch >= L'A' && ch <= L'Z') ch = static_cast<wchar_t>(ch - L'A' + L'a');
        if (ch != suffixLower[i]) return false;
    }
    return true;
}

inline bool isShortcutFileNameWide(std::wstring_view fileName) noexcept {
    return endsWithAsciiNoCaseWide(fileName, L".lnk") ||
           endsWithAsciiNoCaseWide(fileName, L".url") ||
           endsWithAsciiNoCaseWide(fileName, L".appref-ms") ||
           endsWithAsciiNoCaseWide(fileName, L".desklink");
}

inline bool isShortcutStoredRecord(
    const FileIndexStore& store,
    const StoredFileRecord& rec) noexcept {
    if (rec.isDirectory()) return false;
    std::string_view nA;
    std::wstring_view nW;
    store.rawNameView(rec, nA, nW);
    if (rec.isAsciiName()) {
        return endsWithAsciiNoCaseNarrow(nA, ".lnk") ||
               endsWithAsciiNoCaseNarrow(nA, ".url") ||
               endsWithAsciiNoCaseNarrow(nA, ".appref-ms") ||
               endsWithAsciiNoCaseNarrow(nA, ".desklink");
    }
    return isShortcutFileNameWide(nW);
}

inline bool shouldExcludeNonDirRecord(
    const SearchExcludeOptions& excludeOpts,
    bool isShortcut) noexcept {
    return isShortcut ? excludeOpts.excludeShortcuts : excludeOpts.excludeFiles;
}

}  // namespace tools3000::service
