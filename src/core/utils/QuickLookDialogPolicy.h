#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// QuickLookDialogPolicy.h — Windows #32770 文件对话框 QuickLook 空格预览纯策略
//
// 架构特性:
//   1. 100% 离线纯函数，零 HWND / COM / UIA / Win32 API 依赖，极速单测覆盖；
//   2. 热路径严格对齐 DialogEventAndLayoutPolicy 的 SHELLDLL_DefView 文件列表安全边界，
//      彻底避让 Edit / ComboBox / 地址栏 / 搜索框 / 导航树 / Win11 XAML 控件；
//   3. 面包屑路径解析原生支持多语言前缀、盘符根、UNC 路径与系统 KnownFolder 特殊名；
//   4. 文件名裁决在消除「隐藏扩展名歧义」的同时，严格防止另存为底部旧文本污染当前焦点项。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_QUICKLOOKDIALOGPOLICY_H
#define TOOLS3000_CORE_UTILS_QUICKLOOKDIALOGPOLICY_H

#include <algorithm>
#include <cstddef>
#include <cstdint>
#include <cwctype>
#include <string>
#include <string_view>

namespace tools3000::core {

struct DialogBreadcrumbDirResult {
    std::wstring absoluteDir;
    std::wstring specialFolderName;
};

enum class DialogKnownFolderKind : uint8_t {
    None = 0,
    Desktop = 1,
    Documents = 2,
    Downloads = 3,
    Pictures = 4,
    Music = 5,
    Videos = 6,
    Profile = 7,
};

namespace detail {

inline bool isDialogDirectionalMark(wchar_t ch) noexcept {
    return ch == 0x200E || ch == 0x200F || ch == 0xFEFF ||
           (ch >= 0x202A && ch <= 0x202E) ||
           (ch >= 0x2066 && ch <= 0x2069);
}

inline bool isDialogWhitespace(wchar_t ch) noexcept {
    return std::iswspace(ch) != 0 || ch == 0x3000;
}

inline bool isAsciiAlphaW(wchar_t ch) noexcept {
    return (ch >= L'A' && ch <= L'Z') || (ch >= L'a' && ch <= L'z');
}

inline bool equalsIgnoreCaseAsciiOrWide(std::wstring_view a, std::wstring_view b) noexcept {
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); ++i) {
        if (std::towlower(a[i]) != std::towlower(b[i])) {
            return false;
        }
    }
    return true;
}

inline bool startsWithIgnoreCaseW(std::wstring_view hay, std::wstring_view prefix) noexcept {
    if (prefix.empty() || hay.size() < prefix.size()) return false;
    for (size_t i = 0; i < prefix.size(); ++i) {
        if (std::towlower(hay[i]) != std::towlower(prefix[i])) {
            return false;
        }
    }
    return true;
}

inline std::wstring sanitizeAndTrimDialogText(std::wstring_view raw) {
    std::wstring out;
    out.reserve(raw.size());
    for (wchar_t ch : raw) {
        if (!isDialogDirectionalMark(ch)) {
            out.push_back(ch);
        }
    }
    size_t start = 0;
    while (start < out.size() && isDialogWhitespace(out[start])) {
        ++start;
    }
    size_t end = out.size();
    while (end > start && isDialogWhitespace(out[end - 1])) {
        --end;
    }
    return out.substr(start, end - start);
}

inline bool isDrivePathAt(std::wstring_view sv, size_t pos) noexcept {
    return pos + 2 < sv.size() &&
           isAsciiAlphaW(sv[pos]) &&
           sv[pos + 1] == L':' &&
           (sv[pos + 2] == L'\\' || sv[pos + 2] == L'/');
}

inline bool isPlausibleUncPathAt(std::wstring_view sv, size_t pos) noexcept {
    if (pos + 4 >= sv.size()) return false;
    if (sv[pos] != L'\\' || sv[pos + 1] != L'\\') return false;
    if (sv[pos + 2] == L'\\' || sv[pos + 2] == L'/') return false;
    // 要求至少具备 \\server\share 两段结构
    const size_t sep = sv.find_first_of(L"\\/", pos + 2);
    if (sep == std::wstring_view::npos || sep == pos + 2 || sep + 1 >= sv.size()) {
        return false;
    }
    return sv[sep + 1] != L'\\' && sv[sep + 1] != L'/';
}

inline std::wstring normalizeAbsoluteDialogPath(std::wstring_view rawPath) {
    std::wstring path(rawPath);
    for (auto& ch : path) {
        if (ch == L'/') ch = L'\\';
    }
    // 盘符根目录保留 "X:\"；普通子目录或 UNC 路径去掉多余尾部 '\'
    if (isDrivePathAt(path, 0)) {
        while (path.size() > 3 && path.back() == L'\\') {
            path.pop_back();
        }
        return path;
    }
    while (path.size() > 2 && path.back() == L'\\') {
        path.pop_back();
    }
    return path;
}

inline bool isForbiddenDialogAncestorClass(std::wstring_view anc) noexcept {
    return anc == L"UniversalSearchBand" ||
           anc == L"SearchBox" ||
           anc == L"Address Band Root" ||
           anc == L"Breadcrumb Parent" ||
           anc == L"TravelBand" ||
           anc == L"ReBarWindow32";
}

inline bool isSingleExtensionAppended(std::wstring_view candidate, std::wstring_view baseName) noexcept {
    if (baseName.empty() || candidate.size() <= baseName.size() + 1) {
        return false;
    }
    if (!startsWithIgnoreCaseW(candidate, baseName)) {
        return false;
    }
    if (candidate[baseName.size()] != L'.') {
        return false;
    }
    const std::wstring_view ext = candidate.substr(baseName.size() + 1);
    if (ext.empty()) {
        return false;
    }
    for (wchar_t ch : ext) {
        if (ch == L'.' || ch == L'\\' || ch == L'/' || ch == L':' ||
            ch == L'*' || ch == L'?' || ch == L'"' || ch == L'<' ||
            ch == L'>' || ch == L'|' || isDialogWhitespace(ch)) {
            return false;
        }
    }
    return true;
}

inline bool isValidSingleItemName(std::wstring_view name) noexcept {
    if (name.empty() || name == L"." || name == L"..") {
        return false;
    }
    for (wchar_t ch : name) {
        if (ch == L'\\' || ch == L'/' || ch == L':' ||
            ch == L'*' || ch == L'?' || ch == L'"' ||
            ch == L'<' || ch == L'>' || ch == L'|' ||
            ch == L'\r' || ch == L'\n') {
            return false;
        }
    }
    return true;
}

}  // namespace detail

/// 1000Hz 钩子热路径纯策略判定：当前前台是否为标准 Windows #32770 文件对话框且焦点位于文件列表区。
inline bool evaluateFileDialogFastPath(
    std::wstring_view rootClass,
    std::wstring_view focusClass,
    const std::wstring_view* ancestorClasses,
    size_t ancestorCount,
    bool hasCaret,
    bool inMenuMode) noexcept {
    if (rootClass != L"#32770" || hasCaret || inMenuMode || focusClass.empty()) {
        return false;
    }

    // 显式拒绝一切文本输入、组合框、按钮、导航树、工具栏与 Win11 XAML/搜索栏控件
    if (focusClass == L"Edit" ||
        focusClass == L"ComboBox" ||
        focusClass == L"ComboBoxEx32" ||
        focusClass == L"SysTreeView32" ||
        focusClass == L"Button" ||
        focusClass == L"ToolbarWindow32" ||
        focusClass == L"SearchEditBoxWrapperClass" ||
        focusClass == L"AutoSuggestBox" ||
        focusClass == L"DesktopWindowXamlSource" ||
        focusClass == L"Windows.UI.Input.InputSite.WindowClass" ||
        focusClass == L"Microsoft.UI.Content.DesktopChildSiteBridge" ||
        detail::startsWithIgnoreCaseW(focusClass, L"RichEdit")) {
        return false;
    }

    if (focusClass == L"SHELLDLL_DefView") {
        if (ancestorClasses && ancestorCount > 0) {
            for (size_t i = 0; i < ancestorCount; ++i) {
                if (detail::isForbiddenDialogAncestorClass(ancestorClasses[i])) {
                    return false;
                }
            }
        }
        return true;
    }

    if (focusClass != L"DirectUIHWND" && focusClass != L"SysListView32") {
        return false;
    }

    if (!ancestorClasses || ancestorCount == 0) {
        return false;
    }

    bool underDefView = false;
    for (size_t i = 0; i < ancestorCount; ++i) {
        const std::wstring_view anc = ancestorClasses[i];
        if (detail::isForbiddenDialogAncestorClass(anc)) {
            return false;
        }
        if (anc == L"SHELLDLL_DefView") {
            underDefView = true;
        }
    }
    return underDefView;
}

/// 判断给定文本是否表示本地绝对路径（X:\...）或有效 UNC 路径（\\server\share...）。
inline bool isAbsoluteDialogPath(std::wstring_view path) noexcept {
    return detail::isDrivePathAt(path, 0) || detail::isPlausibleUncPathAt(path, 0);
}

/// 解析 #32770 面包屑工具栏文本，兼容任意系统语言前缀、盘符路径、UNC 路径与系统特殊目录名。
inline DialogBreadcrumbDirResult parseDialogBreadcrumbDirectory(std::wstring_view toolbarText) {
    DialogBreadcrumbDirResult res{};
    const std::wstring text = detail::sanitizeAndTrimDialogText(toolbarText);
    if (text.empty()) {
        return res;
    }

    // 情况 1：纯路径无语言前缀（严防将 "C:\..." 第 2 位的盘符冒号误截断为前缀！）
    if (detail::isDrivePathAt(text, 0) || detail::isPlausibleUncPathAt(text, 0)) {
        res.absoluteDir = detail::normalizeAbsoluteDialogPath(text);
        return res;
    }

    // 情况 2：尝试剥离任意语言前缀（支持半角 ':' 与全角 '：'，谨慎避开盘符冒号）
    std::wstring payload = text;
    const size_t colonPos = text.find_first_of(L":\xFF1A");
    if (colonPos != std::wstring::npos) {
        const bool isDriveColon =
            text[colonPos] == L':' &&
            colonPos >= 1 &&
            detail::isDrivePathAt(text, colonPos - 1) &&
            (colonPos == 1 || detail::isDialogWhitespace(text[colonPos - 2]));
        if (isDriveColon) {
            res.absoluteDir = detail::normalizeAbsoluteDialogPath(
                std::wstring_view(text).substr(colonPos - 1));
            return res;
        }
        payload = detail::sanitizeAndTrimDialogText(std::wstring_view(text).substr(colonPos + 1));
        if (payload.empty()) {
            return res;
        }
    }

    // 检查剥离前缀后的 payload 是否直接为绝对路径或 UNC 路径
    if (detail::isDrivePathAt(payload, 0) || detail::isPlausibleUncPathAt(payload, 0)) {
        res.absoluteDir = detail::normalizeAbsoluteDialogPath(payload);
        return res;
    }

    // 兜底：若 payload 中嵌有盘符路径或 UNC 路径（如多层前缀或无冒号空格前缀）
    for (size_t i = 0; i < payload.size(); ++i) {
        if (detail::isDrivePathAt(payload, i) &&
            (i == 0 || detail::isDialogWhitespace(payload[i - 1]) ||
             payload[i - 1] == L':' || payload[i - 1] == L'\xFF1A')) {
            res.absoluteDir = detail::normalizeAbsoluteDialogPath(
                std::wstring_view(payload).substr(i));
            return res;
        }
        if (detail::isPlausibleUncPathAt(payload, i) &&
            (i == 0 || detail::isDialogWhitespace(payload[i - 1]) ||
             payload[i - 1] == L':' || payload[i - 1] == L'\xFF1A')) {
            res.absoluteDir = detail::normalizeAbsoluteDialogPath(
                std::wstring_view(payload).substr(i));
            return res;
        }
    }

    // 情况 3：系统特殊目录名称（如 "桌面" / "Downloads" / "文档"），拒绝含路径分隔符或通配符的非法串
    if (payload.find_first_of(L"\\/*?\"<>|\r\n") != std::wstring::npos) {
        return res;
    }
    res.specialFolderName = std::move(payload);
    return res;
}

/// 离线匹配常见中英文 KnownFolder 显示名别名（供无语言资源/跨语种兜底与离线单测验证）。
inline DialogKnownFolderKind matchDialogKnownFolderAlias(std::wstring_view specialFolderName) {
    const std::wstring clean = detail::sanitizeAndTrimDialogText(specialFolderName);
    if (clean.empty()) return DialogKnownFolderKind::None;

    if (detail::equalsIgnoreCaseAsciiOrWide(clean, L"Desktop") ||
        clean == L"\u684C\u9762") {  // 桌面
        return DialogKnownFolderKind::Desktop;
    }
    if (detail::equalsIgnoreCaseAsciiOrWide(clean, L"Documents") ||
        detail::equalsIgnoreCaseAsciiOrWide(clean, L"My Documents") ||
        clean == L"\u6587\u6863" ||              // 文档
        clean == L"\u6211\u7684\u6587\u6863" ||  // 我的文档
        clean == L"\u6587\u4EF6") {              // 文件 (繁中)
        return DialogKnownFolderKind::Documents;
    }
    if (detail::equalsIgnoreCaseAsciiOrWide(clean, L"Downloads") ||
        clean == L"\u4E0B\u8F7D" ||              // 下载
        clean == L"\u4E0B\u8F09") {              // 下載 (繁中)
        return DialogKnownFolderKind::Downloads;
    }
    if (detail::equalsIgnoreCaseAsciiOrWide(clean, L"Pictures") ||
        detail::equalsIgnoreCaseAsciiOrWide(clean, L"My Pictures") ||
        clean == L"\u56FE\u7247" ||              // 图片
        clean == L"\u6211\u7684\u56FE\u7247" ||  // 我的图片
        clean == L"\u5716\u7247") {              // 圖片 (繁中)
        return DialogKnownFolderKind::Pictures;
    }
    if (detail::equalsIgnoreCaseAsciiOrWide(clean, L"Music") ||
        detail::equalsIgnoreCaseAsciiOrWide(clean, L"My Music") ||
        clean == L"\u97F3\u4E50" ||              // 音乐
        clean == L"\u6211\u7684\u97F3\u4E50" ||  // 我的音乐
        clean == L"\u97F3\u6A02") {              // 音樂 (繁中)
        return DialogKnownFolderKind::Music;
    }
    if (detail::equalsIgnoreCaseAsciiOrWide(clean, L"Videos") ||
        detail::equalsIgnoreCaseAsciiOrWide(clean, L"My Videos") ||
        clean == L"\u89C6\u9891" ||              // 视频
        clean == L"\u6211\u7684\u89C6\u9891" ||  // 我的视频
        clean == L"\u5F71\u7247") {              // 影片 (繁中)
        return DialogKnownFolderKind::Videos;
    }
    if (detail::equalsIgnoreCaseAsciiOrWide(clean, L"Profile")) {
        return DialogKnownFolderKind::Profile;
    }
    return DialogKnownFolderKind::None;
}

/// 解析 #32770 底部文件名编辑框候选文本：
/// 支持引号多选取首项（"a.txt" "b.txt" -> a.txt），拒绝通配符过滤串（*.md / *.* / ?.txt）。
inline std::wstring parseDialogFileNameEditCandidate(std::wstring_view editText) {
    std::wstring text = detail::sanitizeAndTrimDialogText(editText);
    if (text.empty()) {
        return {};
    }

    if (text.front() == L'"') {
        const size_t closeQuote = text.find(L'"', 1);
        if (closeQuote != std::wstring::npos) {
            text = detail::sanitizeAndTrimDialogText(std::wstring_view(text).substr(1, closeQuote - 1));
        } else {
            text = detail::sanitizeAndTrimDialogText(std::wstring_view(text).substr(1));
        }
    }

    if (text.empty() || text == L"." || text == L"..") {
        return {};
    }

    // 拒绝通配符过滤器（*.md / ?）及非法字符
    if (text.find_first_of(L"*?\"<>|\r\n") != std::wstring::npos) {
        return {};
    }

    if (isAbsoluteDialogPath(text)) {
        // 驱动器路径仅允许索引 1 处一个冒号；UNC 路径不允许出现冒号
        const size_t colonStart = detail::isDrivePathAt(text, 0) ? 2 : 0;
        if (text.find(L':', colonStart) != std::wstring::npos) {
            return {};
        }
        return detail::normalizeAbsoluteDialogPath(text);
    }

    // 非绝对路径不允许携带冒号
    if (text.find(L':') != std::wstring::npos) {
        return {};
    }
    return text;
}

/// 裁决对话框列表焦点项名称与文件名编辑框候选：
///   - 若 focusedItemName 有效：仅当 editCandidate 恰好为 focusedItemName + "." + ext（无路径分隔符）时采用 editCandidate，
///     消除隐藏扩展名歧义；否则严格坚持 focusedItemName（杜绝另存为旧文本污染，100% 兼容选择文件夹对话框）；
///   - 若 focusedItemName 为空或无效，回退 editCandidate。
inline std::wstring selectBestDialogItemName(
    std::wstring_view focusedItemName,
    std::wstring_view editCandidate) {
    const std::wstring cleanFocus = detail::sanitizeAndTrimDialogText(focusedItemName);
    const std::wstring cleanEdit = parseDialogFileNameEditCandidate(editCandidate);

    if (detail::isValidSingleItemName(cleanFocus)) {
        if (!cleanEdit.empty() &&
            cleanEdit.find_first_of(L"\\/") == std::wstring::npos &&
            detail::isSingleExtensionAppended(cleanEdit, cleanFocus)) {
            return cleanEdit;
        }
        return cleanFocus;
    }

    return cleanEdit;
}

/// 校验一个已存在的绝对路径候选（通常来自底部编辑框）是否与当前列表焦点项一致（或焦点项为空）。
inline bool doesAbsolutePathMatchFocusedItem(
    std::wstring_view absPath,
    std::wstring_view focusedItemName) {
    if (!isAbsoluteDialogPath(absPath)) {
        return false;
    }
    const std::wstring cleanFocus = detail::sanitizeAndTrimDialogText(focusedItemName);
    if (!detail::isValidSingleItemName(cleanFocus)) {
        return true;
    }

    // 提取路径末段名称
    size_t end = absPath.size();
    while (end > 0 && (absPath[end - 1] == L'\\' || absPath[end - 1] == L'/')) {
        --end;
    }
    if (end == 0) {
        return false;
    }
    const size_t sep = absPath.find_last_of(L"\\/", end - 1);
    const std::wstring_view leaf =
        (sep == std::wstring_view::npos) ? absPath.substr(0, end) : absPath.substr(sep + 1, end - sep - 1);
    if (leaf.empty()) {
        return false;
    }

    return detail::equalsIgnoreCaseAsciiOrWide(leaf, cleanFocus) ||
           detail::isSingleExtensionAppended(leaf, cleanFocus);
}

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_UTILS_QUICKLOOKDIALOGPOLICY_H
