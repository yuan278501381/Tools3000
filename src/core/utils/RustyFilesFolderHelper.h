#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// RustyFilesFolderHelper — RustyFiles (Rust/GPUI) 4 通道无阻塞活动目录探测 (SSOT)
//
// 架构职责（供 ActiveFolderDetector.cpp 与 ExplorerTracker.cpp 共同复用）：
//   通道 1 — 窗口标题完整路径提取：支持前后缀装饰、括号路径、UNC 与 file:/// URI。
//   通道 2 — 会话/状态文件增量缓存读取 + 多标签标题文件夹名消歧：
//            按 RUSTYFILES_CONFIG_DIR（目标进程环境/当前用户环境/命令行）->
//            %APPDATA%\rustyfiles -> %LOCALAPPDATA%\rustyfiles 优先级扫描，
//            以 (mtime, fileSize) 轻量缓存实现 0 重复解析，开放协作文件最高优先。
//   通道 3 — 扩展有界 UIA 探测（面向 GPUI AccessKit / 现代第三方自绘管理器）：
//            覆盖 Edit / ComboBox / Text / Button，严格有界节点与超时护栏，
//            并内置面包屑片段智能拼接纯函数 assemblePathFromBreadcrumbTokens。
//   通道 4 — 开放窗口 GlobalAtom 属性与目标进程 CWD 兜底（过滤安装目录与系统目录）。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_RUSTYFILESFOLDERHELPER_H
#define TOOLS3000_CORE_UTILS_RUSTYFILESFOLDERHELPER_H

#include "core/utils/ActiveFolderDetector.h"
#include "core/utils/WinUtils.h"

#include <windows.h>
#include <knownfolders.h>
#include <shlobj.h>

#include <nlohmann/json.hpp>

#include <algorithm>
#include <array>
#include <chrono>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <cwctype>
#include <functional>
#include <mutex>
#include <string>
#include <string_view>
#include <unordered_map>
#include <unordered_set>
#include <vector>

namespace tools3000::core {

// ── 常量治理（零硬编码魔术字面量） ──────────────────────────────────────────

inline constexpr size_t kRustyFilesMaxSessionFileBytes = 2u * 1024u * 1024u;  // 2 MB 单文件上限
inline constexpr size_t kRustyFilesMaxScannedFiles = 24u;
inline constexpr size_t kRustyFilesMaxStateCacheEntries = 64u;
inline constexpr int kRustyFilesMaxJsonDepth = 12;
inline constexpr int kRustyFilesMaxUiaScanElements = 48;
inline constexpr uint32_t kRustyFilesUiaTimeoutMs = 70u;
inline constexpr size_t kRustyFilesMaxRemoteEnvBytes = 128u * 1024u;
inline constexpr size_t kRustyFilesMaxRemoteCwdBytes = 4096u;
inline constexpr uintptr_t kWin32MinStringAtom = 0xC000u;
inline constexpr uintptr_t kWin32MaxStringAtom = 0xFFFFu;
inline constexpr size_t kRustyFilesMaxDirHandleInspectCount = 256u;
inline constexpr uint32_t kRustyFilesDirHandleProbeBudgetMs = 25u;
inline constexpr size_t kRustyFilesMaxTargetPidCollectedHandles = 2048u;
inline constexpr size_t kRustyFilesInitialHandleInfoBytes = 1u * 1024u * 1024u;
inline constexpr size_t kRustyFilesMaxHandleInfoBytes = 32u * 1024u * 1024u;
inline constexpr int kRustyFilesMaxHandleQueryRetries = 4;

/// 通道 2 解析后的单个会话/状态文件结构化快照
struct RustyFilesParsedState {
    std::wstring explicitActivePathW;
    std::wstring lastVisitedPathW;
    int activeTabIndex = -1;
    std::vector<std::wstring> tabPathsW;
    std::vector<std::wstring> historyAndBookmarkPathsW;
    std::vector<std::wstring> allCandidatePathsW;
    bool isExplicitOpenProtocolFile = false;
};

/// RustyFiles 多标签与活动目录融合探测结果
struct RustyFilesFolderSnapshot {
    bool valid = false;
    std::wstring activeFolderW;
    std::vector<std::wstring> allOpenFoldersW;
};

namespace rustyfiles_detail {

inline wchar_t toLowerAsciiW(wchar_t ch) noexcept {
    if (ch >= L'A' && ch <= L'Z') {
        return static_cast<wchar_t>(ch + (L'a' - L'A'));
    }
    return ch;
}

inline char toLowerAsciiA(char ch) noexcept {
    if (ch >= 'A' && ch <= 'Z') {
        return static_cast<char>(ch + ('a' - 'A'));
    }
    return ch;
}

inline bool equalsIgnoreCaseW(std::wstring_view a, std::wstring_view b) noexcept {
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); ++i) {
        if (std::towlower(a[i]) != std::towlower(b[i])) return false;
    }
    return true;
}

inline bool equalsIgnoreCaseA(std::string_view a, std::string_view b) noexcept {
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); ++i) {
        if (toLowerAsciiA(a[i]) != toLowerAsciiA(b[i])) return false;
    }
    return true;
}

inline std::wstring toLowerW(std::wstring_view s) {
    std::wstring out;
    out.reserve(s.size());
    for (wchar_t ch : s) {
        out.push_back(static_cast<wchar_t>(std::towlower(ch)));
    }
    return out;
}

inline std::string toLowerA(std::string_view s) {
    std::string out;
    out.reserve(s.size());
    for (char ch : s) {
        out.push_back(toLowerAsciiA(ch));
    }
    return out;
}

inline std::wstring_view trimViewW(std::wstring_view s) noexcept {
    while (!s.empty() && std::iswspace(s.front())) s.remove_prefix(1);
    while (!s.empty() && std::iswspace(s.back())) s.remove_suffix(1);
    return s;
}

inline std::wstring trimW(std::wstring_view s) {
    return std::wstring(trimViewW(s));
}

inline std::string_view trimViewA(std::string_view s) noexcept {
    while (!s.empty() && (s.front() == ' ' || s.front() == '\t' || s.front() == '\r' || s.front() == '\n')) {
        s.remove_prefix(1);
    }
    while (!s.empty() && (s.back() == ' ' || s.back() == '\t' || s.back() == '\r' || s.back() == '\n')) {
        s.remove_suffix(1);
    }
    return s;
}

inline bool isBidiControlChar(wchar_t ch) noexcept {
    return ch == 0x200E || ch == 0x200F ||
           (ch >= 0x202A && ch <= 0x202E) ||
           (ch >= 0x2066 && ch <= 0x2069);
}

inline std::wstring stripBidiChars(std::wstring_view raw) {
    std::wstring out;
    out.reserve(raw.size());
    for (wchar_t ch : raw) {
        if (!isBidiControlChar(ch)) {
            out.push_back(ch);
        }
    }
    return out;
}

inline int hexDigitValW(wchar_t ch) noexcept {
    if (ch >= L'0' && ch <= L'9') return ch - L'0';
    if (ch >= L'a' && ch <= L'f') return 10 + (ch - L'a');
    if (ch >= L'A' && ch <= L'F') return 10 + (ch - L'A');
    return -1;
}

inline bool startsWithFileSchemeW(std::wstring_view s) noexcept {
    if (s.size() < 7) return false;
    static constexpr wchar_t kPrefix[7] = {L'f', L'i', L'l', L'e', L':', L'/', L'/'};
    for (size_t i = 0; i < 7; ++i) {
        if (toLowerAsciiW(s[i]) != kPrefix[i]) return false;
    }
    return true;
}

inline std::wstring decodePercentUtf8W(std::wstring_view encoded) {
    std::wstring out;
    out.reserve(encoded.size());
    std::string byteRun;

    auto flushBytes = [&]() {
        if (byteRun.empty()) return;
        int wlen = MultiByteToWideChar(
            CP_UTF8, MB_ERR_INVALID_CHARS, byteRun.data(), static_cast<int>(byteRun.size()), nullptr, 0);
        UINT cp = CP_UTF8;
        DWORD flags = MB_ERR_INVALID_CHARS;
        if (wlen <= 0) {
            cp = CP_ACP;
            flags = 0;
            wlen = MultiByteToWideChar(cp, flags, byteRun.data(), static_cast<int>(byteRun.size()), nullptr, 0);
        }
        if (wlen > 0) {
            std::wstring decoded(static_cast<size_t>(wlen), L'\0');
            MultiByteToWideChar(cp, flags, byteRun.data(), static_cast<int>(byteRun.size()), decoded.data(), wlen);
            out += decoded;
        }
        byteRun.clear();
    };

    for (size_t i = 0; i < encoded.size(); ++i) {
        if (encoded[i] == L'%' && i + 2 < encoded.size()) {
            const int hi = hexDigitValW(encoded[i + 1]);
            const int lo = hexDigitValW(encoded[i + 2]);
            if (hi >= 0 && lo >= 0) {
                byteRun.push_back(static_cast<char>((hi << 4) | lo));
                i += 2;
                continue;
            }
        }
        flushBytes();
        out.push_back(encoded[i]);
    }
    flushBytes();
    return out;
}

inline std::wstring decodeFileUriToPathW(std::wstring_view uri) {
    if (!startsWithFileSchemeW(uri)) return {};
    const size_t endPos = uri.find_first_of(L"?#");
    std::wstring body(uri.substr(7, endPos == std::wstring_view::npos ? std::wstring_view::npos : (endPos - 7)));

    bool isUnc = false;
    if (!body.empty() && (body[0] == L'/' || body[0] == L'\\')) {
        size_t slashCount = 0;
        while (slashCount < body.size() && (body[slashCount] == L'/' || body[slashCount] == L'\\')) {
            ++slashCount;
        }
        if (slashCount >= 2) {
            isUnc = true;
        }
        body.erase(0, slashCount);
    } else if (body.size() >= 10) {
        const std::wstring head = toLowerW(std::wstring_view(body).substr(0, 10));
        if (head == L"localhost/" || head == L"localhost\\") {
            body.erase(0, 10);
        } else {
            isUnc = true;
        }
    } else if (!body.empty()) {
        if (!(body.size() >= 2 && std::iswalpha(body[0]) && (body[1] == L':' || body[1] == L'|'))) {
            isUnc = true;
        }
    }

    std::wstring decoded = decodePercentUtf8W(body);
    if (decoded.empty()) return {};
    if (!isUnc && decoded.size() >= 2 && std::iswalpha(decoded[0]) && decoded[1] == L'|') {
        decoded[1] = L':';
    }
    for (wchar_t& ch : decoded) {
        if (ch == L'/') ch = L'\\';
    }
    if (isUnc) {
        decoded = L"\\\\" + decoded;
    }
    return decoded;
}

inline std::wstring decodeBytesToWide(std::string_view rawBytes) {
    if (rawBytes.empty()) return {};
    // UTF-16LE BOM
    if (rawBytes.size() >= 2 &&
        static_cast<unsigned char>(rawBytes[0]) == 0xFF &&
        static_cast<unsigned char>(rawBytes[1]) == 0xFE) {
        const size_t wcharCount = (rawBytes.size() - 2) / 2;
        std::wstring out(wcharCount, L'\0');
        if (wcharCount > 0) {
            std::memcpy(out.data(), rawBytes.data() + 2, wcharCount * sizeof(wchar_t));
        }
        return out;
    }
    // UTF-16BE BOM
    if (rawBytes.size() >= 2 &&
        static_cast<unsigned char>(rawBytes[0]) == 0xFE &&
        static_cast<unsigned char>(rawBytes[1]) == 0xFF) {
        const size_t wcharCount = (rawBytes.size() - 2) / 2;
        std::wstring out(wcharCount, L'\0');
        for (size_t i = 0; i < wcharCount; ++i) {
            const uint16_t hi = static_cast<unsigned char>(rawBytes[2 + i * 2]);
            const uint16_t lo = static_cast<unsigned char>(rawBytes[2 + i * 2 + 1]);
            out[i] = static_cast<wchar_t>((hi << 8) | lo);
        }
        return out;
    }
    bool hadUtf8Bom = false;
    if (rawBytes.size() >= 3 &&
        static_cast<unsigned char>(rawBytes[0]) == 0xEF &&
        static_cast<unsigned char>(rawBytes[1]) == 0xBB &&
        static_cast<unsigned char>(rawBytes[2]) == 0xBF) {
        rawBytes.remove_prefix(3);
        hadUtf8Bom = true;
    }
    if (rawBytes.empty()) return {};
    UINT cp = CP_UTF8;
    DWORD flags = hadUtf8Bom ? 0u : static_cast<DWORD>(MB_ERR_INVALID_CHARS);
    int needed = MultiByteToWideChar(cp, flags, rawBytes.data(), static_cast<int>(rawBytes.size()), nullptr, 0);
    if (needed <= 0 && !hadUtf8Bom) {
        cp = CP_ACP;
        flags = 0;
        needed = MultiByteToWideChar(cp, flags, rawBytes.data(), static_cast<int>(rawBytes.size()), nullptr, 0);
    }
    if (needed <= 0) return {};
    std::wstring out(static_cast<size_t>(needed), L'\0');
    MultiByteToWideChar(cp, flags, rawBytes.data(), static_cast<int>(rawBytes.size()), out.data(), needed);
    return out;
}

inline std::string decodeBytesToUtf8(std::string_view rawBytes) {
    if (rawBytes.empty()) return {};
    if (rawBytes.size() >= 2 &&
        ((static_cast<unsigned char>(rawBytes[0]) == 0xFF && static_cast<unsigned char>(rawBytes[1]) == 0xFE) ||
         (static_cast<unsigned char>(rawBytes[0]) == 0xFE && static_cast<unsigned char>(rawBytes[1]) == 0xFF))) {
        return WinUtils::wstringToUtf8(decodeBytesToWide(rawBytes));
    }
    if (rawBytes.size() >= 3 &&
        static_cast<unsigned char>(rawBytes[0]) == 0xEF &&
        static_cast<unsigned char>(rawBytes[1]) == 0xBB &&
        static_cast<unsigned char>(rawBytes[2]) == 0xBF) {
        rawBytes.remove_prefix(3);
    }
    return std::string(rawBytes);
}

inline void stripUnmatchedClosingDelimiter(std::wstring& candidate, wchar_t prevChar) {
    auto trimPair = [&](wchar_t openCh, wchar_t closeCh) {
        if (prevChar != openCh) return;
        while (!candidate.empty() && candidate.back() == closeCh) {
            int balance = 0;
            for (wchar_t c : candidate) {
                if (c == openCh) ++balance;
                else if (c == closeCh) --balance;
            }
            if (balance < 0) {
                candidate.pop_back();
                while (!candidate.empty() && std::iswspace(candidate.back())) {
                    candidate.pop_back();
                }
            } else {
                break;
            }
        }
    };
    trimPair(L'(', L')');
    trimPair(L'[', L']');
    trimPair(L'{', L'}');
}

inline bool isTitleSeparatorAt(std::wstring_view text, size_t idx) noexcept {
    if (idx + 2 >= text.size() || text[idx] != L' ') return false;
    const wchar_t mid = text[idx + 1];
    return (mid == L'-' || mid == L'\u2014' || mid == L'\u2013' || mid == L'|' ||
            mid == L'\u00B7' || mid == L'\u2022' || mid == L'\u30FB') &&
           text[idx + 2] == L' ';
}

inline bool isTightTitleDelimiterChar(wchar_t ch) noexcept {
    return ch == L'|' || ch == L'\u2014' || ch == L'\u00B7' || ch == L'\u2022' || ch == L'\u30FB';
}

inline std::string_view stripTomlKeyQuotesA(std::string_view key) noexcept {
    key = trimViewA(key);
    if (key.size() >= 2 &&
        ((key.front() == '"' && key.back() == '"') ||
         (key.front() == '\'' && key.back() == '\''))) {
        return key.substr(1, key.size() - 2);
    }
    return key;
}

inline std::string extractTomlLeafKeyLowerA(std::string_view rawKey) {
    const std::string_view trimmed = trimViewA(rawKey);
    const size_t dot = trimmed.rfind('.');
    const std::string_view leaf = (dot == std::string_view::npos) ? trimmed : trimmed.substr(dot + 1);
    return toLowerA(stripTomlKeyQuotesA(leaf));
}

inline bool isDisallowedNonFolderKeyA(std::string_view keyLower) noexcept {
    static constexpr std::string_view kBlocked[] = {
        "editor", "external_editor", "terminal", "shell", "font", "font_path", "font_file",
        "icon", "icon_path", "theme", "theme_path", "theme_file", "log", "log_file", "log_path",
        "executable", "binary", "bin_path", "plugin", "plugin_path", "keybindings",
        "config_path", "config_file", "cache_file", "db_path", "database", "wallpaper",
        "background_image", "custom_css"
    };
    for (const auto& blk : kBlocked) {
        if (keyLower == blk) return true;
    }
    return false;
}

inline bool isExplicitActivePathKeyA(std::string_view keyLower) noexcept {
    static constexpr std::string_view kKeys[] = {
        "active_path", "activepath", "active_folder", "activefolder",
        "active_dir", "activedir", "active_directory", "activedirectory",
        "current_dir", "currentdir", "current_path", "currentpath",
        "current_folder", "currentfolder", "current_directory", "currentdirectory",
        "working_dir", "workingdir", "cwd", "focused_path", "focusedpath"
    };
    for (const auto& k : kKeys) {
        if (keyLower == k) return true;
    }
    return false;
}

inline bool isLastVisitedPathKeyA(std::string_view keyLower) noexcept {
    static constexpr std::string_view kKeys[] = {
        "last_path", "lastpath", "last_dir", "lastdir", "last_folder", "lastfolder",
        "last_directory", "lastdirectory", "last_opened", "lastopened",
        "last_visited", "lastvisited"
    };
    for (const auto& k : kKeys) {
        if (keyLower == k) return true;
    }
    return false;
}

inline bool isGenericPathKeyA(std::string_view keyLower) noexcept {
    static constexpr std::string_view kKeys[] = {
        "path", "dir", "directory", "folder", "location", "url", "uri",
        "default_path", "defaultpath", "default_dir", "defaultdir",
        "startup_dir", "startupdir", "startup_path", "startuppath", "root"
    };
    for (const auto& k : kKeys) {
        if (keyLower == k) return true;
    }
    return false;
}

inline bool isActiveTabIndexKeyA(std::string_view keyLower) noexcept {
    static constexpr std::string_view kKeys[] = {
        "active_tab", "activetab", "active_tab_index", "activetabindex",
        "selected_tab", "selectedtab", "current_tab", "currenttab",
        "active_pane", "activepane", "focused_pane", "focusedpane",
        "active_index", "activeindex"
    };
    for (const auto& k : kKeys) {
        if (keyLower == k) return true;
    }
    return false;
}

inline bool isActiveBoolFlagKeyA(std::string_view keyLower) noexcept {
    return keyLower == "active" || keyLower == "is_active" || keyLower == "isactive" ||
           keyLower == "focused" || keyLower == "is_focused" || keyLower == "selected" ||
           keyLower == "current";
}

inline bool isTabsArrayKeyA(std::string_view keyLower) noexcept {
    return keyLower == "tabs" || keyLower == "open_tabs" || keyLower == "opentabs" ||
           keyLower == "tab_list" || keyLower == "tablist" ||
           keyLower == "sessions" || keyLower == "open_sessions" || keyLower == "session_tabs";
}

inline bool isHistoryOrBookmarkKeyA(std::string_view keyLower) noexcept {
    static constexpr std::string_view kKeys[] = {
        "recent", "recent_paths", "recentpaths", "recent_dirs", "recentdirs",
        "recent_folders", "recentfolders", "history", "path_history", "pathhistory",
        "bookmarks", "favorites", "favourites", "pinned", "pinned_folders", "pinned_dirs"
    };
    for (const auto& k : kKeys) {
        if (keyLower == k) return true;
    }
    return false;
}

inline void appendUniquePathW(std::vector<std::wstring>& vec, const std::wstring& normalizedDir) {
    if (normalizedDir.empty()) return;
    for (const auto& existing : vec) {
        if (equalsIgnoreCaseW(existing, normalizedDir)) return;
    }
    vec.push_back(normalizedDir);
}

inline std::wstring readBoundedFileBytesToString(const std::wstring& filePath, std::string& outBytes) {
    outBytes.clear();
    HANDLE hFile = CreateFileW(
        filePath.c_str(),
        GENERIC_READ,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        nullptr,
        OPEN_EXISTING,
        FILE_ATTRIBUTE_NORMAL | FILE_FLAG_SEQUENTIAL_SCAN,
        nullptr);
    if (hFile == INVALID_HANDLE_VALUE) {
        return {};
    }
    LARGE_INTEGER fileSize{};
    if (!GetFileSizeEx(hFile, &fileSize) || fileSize.QuadPart <= 0 ||
        static_cast<uint64_t>(fileSize.QuadPart) > kRustyFilesMaxSessionFileBytes) {
        CloseHandle(hFile);
        return {};
    }
    const size_t targetSize = static_cast<size_t>(fileSize.QuadPart);
    outBytes.resize(targetSize);
    size_t totalRead = 0;
    while (totalRead < targetSize) {
        DWORD chunk = 0;
        const DWORD want = static_cast<DWORD>((std::min<size_t>)(targetSize - totalRead, 65536u));
        if (!ReadFile(hFile, outBytes.data() + totalRead, want, &chunk, nullptr) || chunk == 0) {
            break;
        }
        totalRead += chunk;
    }
    CloseHandle(hFile);
    outBytes.resize(totalRead);
    return filePath;
}

// ── 轻量增量状态文件缓存（按 filePathLower + mtime + fileSize 校验，0 重复 IO） ─

struct CachedStateFileEntry {
    uint64_t mtime100ns = 0;
    uint64_t fileSize = 0;
    RustyFilesParsedState parsed;
};

struct StateCacheStore {
    std::mutex mutex;
    std::unordered_map<std::wstring, CachedStateFileEntry> entries;
    uint64_t hitCount = 0;
};

inline StateCacheStore& stateCacheStore() {
    static StateCacheStore s_store;
    return s_store;
}

// 远程进程只读 PEB 查询实现下沉至 ActiveFolderDetector.cpp（由 ActiveFolderDetector.h 导出）

inline std::wstring readEnvVarW(const wchar_t* name) {
    if (!name || !*name) return {};
    const DWORD needed = GetEnvironmentVariableW(name, nullptr, 0);
    if (needed == 0 || needed > 32768) return {};
    std::wstring buf(needed, L'\0');
    const DWORD copied = GetEnvironmentVariableW(name, buf.data(), needed);
    if (copied == 0 || copied >= needed) return {};
    buf.resize(copied);
    return trimW(buf);
}

inline std::wstring readUserRegistryEnvVarW(const wchar_t* name) {
    if (!name || !*name) return {};
    DWORD type = 0;
    DWORD cbData = 0;
    constexpr DWORD kRegFlags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
    if (RegGetValueW(HKEY_CURRENT_USER, L"Environment", name, kRegFlags,
                     &type, nullptr, &cbData) != ERROR_SUCCESS ||
        cbData < sizeof(wchar_t) || cbData > 32768) {
        return {};
    }
    std::wstring buf(cbData / sizeof(wchar_t), L'\0');
    if (RegGetValueW(HKEY_CURRENT_USER, L"Environment", name, kRegFlags,
                     &type, buf.data(), &cbData) != ERROR_SUCCESS) {
        return {};
    }
    while (!buf.empty() && buf.back() == L'\0') buf.pop_back();
    if (buf.empty()) return {};
    if (type == REG_EXPAND_SZ || buf.find(L'%') != std::wstring::npos) {
        const DWORD expLen = ExpandEnvironmentStringsW(buf.c_str(), nullptr, 0);
        if (expLen > 1 && expLen <= 32768) {
            std::wstring expanded(expLen, L'\0');
            const DWORD written = ExpandEnvironmentStringsW(buf.c_str(), expanded.data(), expLen);
            if (written > 1 && written <= expLen) {
                expanded.resize(written - 1);
                return trimW(expanded);
            }
        }
    }
    return trimW(buf);
}

inline std::wstring getKnownFolderPathW(REFKNOWNFOLDERID folderId, const wchar_t* fallbackEnvVar) {
    PWSTR rawPath = nullptr;
    if (SUCCEEDED(SHGetKnownFolderPath(folderId, KF_FLAG_DEFAULT, nullptr, &rawPath)) && rawPath) {
        std::wstring result(rawPath);
        CoTaskMemFree(rawPath);
        if (!result.empty()) return result;
    }
    return readEnvVarW(fallbackEnvVar);
}

inline std::wstring extractConfigDirFromCommandLineW(std::wstring_view cmdLine) {
    if (cmdLine.empty()) return {};
    const std::wstring lower = toLowerW(cmdLine);
    static constexpr std::wstring_view kFlags[] = {
        L"--config-dir=",
        L"--config=",
        L"--config-dir ",
    };
    for (const auto& flag : kFlags) {
        const size_t pos = lower.find(flag);
        if (pos == std::wstring::npos) continue;
        size_t valStart = pos + flag.size();
        while (valStart < cmdLine.size() && std::iswspace(cmdLine[valStart])) ++valStart;
        if (valStart >= cmdLine.size()) continue;
        if (cmdLine[valStart] == L'"') {
            const size_t closeQ = cmdLine.find(L'"', valStart + 1);
            if (closeQ != std::wstring_view::npos && closeQ > valStart + 1) {
                return std::wstring(cmdLine.substr(valStart + 1, closeQ - valStart - 1));
            }
        } else {
            size_t valEnd = valStart;
            while (valEnd < cmdLine.size() && !std::iswspace(cmdLine[valEnd])) ++valEnd;
            if (valEnd > valStart) {
                return std::wstring(cmdLine.substr(valStart, valEnd - valStart));
            }
        }
    }
    return {};
}

inline std::wstring readWindowTextBoundedW(HWND hwnd, size_t maxChars = MAX_PATH * 2) {
    if (!hwnd || !IsWindow(hwnd) || maxChars < 2) return {};
    std::wstring buf(maxChars, L'\0');
    DWORD_PTR copied = 0;
    if (!SendMessageTimeoutW(hwnd, WM_GETTEXT, static_cast<WPARAM>(maxChars),
                             reinterpret_cast<LPARAM>(buf.data()),
                             SMTO_ABORTIFHUNG | SMTO_BLOCK, 30, &copied) ||
        copied == 0) {
        return {};
    }
    buf.resize((std::min)(static_cast<size_t>(copied), maxChars - 1));
    return buf;
}

inline std::wstring unescapeTomlBasicStringW(std::string_view raw) {
    std::string utf8;
    utf8.reserve(raw.size());
    auto appendCodePointUtf8 = [&](uint32_t cp) {
        if (cp <= 0x7Fu) {
            utf8.push_back(static_cast<char>(cp));
        } else if (cp <= 0x7FFu) {
            utf8.push_back(static_cast<char>(0xC0u | (cp >> 6)));
            utf8.push_back(static_cast<char>(0x80u | (cp & 0x3Fu)));
        } else if (cp <= 0xFFFFu) {
            utf8.push_back(static_cast<char>(0xE0u | (cp >> 12)));
            utf8.push_back(static_cast<char>(0x80u | ((cp >> 6) & 0x3Fu)));
            utf8.push_back(static_cast<char>(0x80u | (cp & 0x3Fu)));
        } else if (cp <= 0x10FFFFu) {
            utf8.push_back(static_cast<char>(0xF0u | (cp >> 18)));
            utf8.push_back(static_cast<char>(0x80u | ((cp >> 12) & 0x3Fu)));
            utf8.push_back(static_cast<char>(0x80u | ((cp >> 6) & 0x3Fu)));
            utf8.push_back(static_cast<char>(0x80u | (cp & 0x3Fu)));
        }
    };

    for (size_t i = 0; i < raw.size(); ++i) {
        if (raw[i] == '\\' && i + 1 < raw.size()) {
            const char next = raw[i + 1];
            switch (next) {
                case '\\': utf8.push_back('\\'); ++i; continue;
                case '"':  utf8.push_back('"');  ++i; continue;
                case 'n':  utf8.push_back('\n'); ++i; continue;
                case 'r':  utf8.push_back('\r'); ++i; continue;
                case 't':  utf8.push_back('\t'); ++i; continue;
                case 'b':  utf8.push_back('\b'); ++i; continue;
                case 'f':  utf8.push_back('\f'); ++i; continue;
                case 'u':
                case 'U': {
                    const size_t digits = (next == 'u') ? 4u : 8u;
                    if (i + 1 + digits < raw.size()) {
                        uint32_t cp = 0;
                        bool ok = true;
                        for (size_t d = 0; d < digits; ++d) {
                            const int hv = hexDigitValW(static_cast<wchar_t>(static_cast<unsigned char>(raw[i + 2 + d])));
                            if (hv < 0) {
                                ok = false;
                                break;
                            }
                            cp = (cp << 4) | static_cast<uint32_t>(hv);
                        }
                        if (ok) {
                            appendCodePointUtf8(cp);
                            i += 1 + digits;
                            continue;
                        }
                    }
                    break;
                }
                default:
                    break;
            }
        }
        utf8.push_back(raw[i]);
    }
    return WinUtils::utf8ToWstring(utf8);
}

inline std::string stripTomlCommentOutsideStrings(std::string_view line) {
    bool inDouble = false;
    bool inSingle = false;
    bool escaped = false;
    for (size_t i = 0; i < line.size(); ++i) {
        const char ch = line[i];
        if (inDouble) {
            if (escaped) {
                escaped = false;
            } else if (ch == '\\') {
                escaped = true;
            } else if (ch == '"') {
                inDouble = false;
            }
        } else if (inSingle) {
            if (ch == '\'') {
                inSingle = false;
            }
        } else {
            if (ch == '"') {
                inDouble = true;
            } else if (ch == '\'') {
                inSingle = true;
            } else if (ch == '#') {
                return std::string(line.substr(0, i));
            }
        }
    }
    return std::string(line);
}

inline std::vector<std::wstring> extractTomlStringsFromValue(std::string_view val) {
    std::vector<std::wstring> out;
    size_t i = 0;
    while (i < val.size()) {
        if (val[i] == '"') {
            if (i + 2 < val.size() && val[i + 1] == '"' && val[i + 2] == '"') {
                const size_t closePos = val.find("\"\"\"", i + 3);
                if (closePos == std::string_view::npos) break;
                out.push_back(unescapeTomlBasicStringW(val.substr(i + 3, closePos - (i + 3))));
                i = closePos + 3;
                continue;
            }
            size_t j = i + 1;
            bool esc = false;
            while (j < val.size()) {
                if (esc) {
                    esc = false;
                } else if (val[j] == '\\') {
                    esc = true;
                } else if (val[j] == '"') {
                    break;
                }
                ++j;
            }
            if (j < val.size()) {
                out.push_back(unescapeTomlBasicStringW(val.substr(i + 1, j - (i + 1))));
                i = j + 1;
                continue;
            }
            break;
        }
        if (val[i] == '\'') {
            if (i + 2 < val.size() && val[i + 1] == '\'' && val[i + 2] == '\'') {
                const size_t closePos = val.find("'''", i + 3);
                if (closePos == std::string_view::npos) break;
                out.push_back(WinUtils::utf8ToWstring(std::string(val.substr(i + 3, closePos - (i + 3)))));
                i = closePos + 3;
                continue;
            }
            const size_t closePos = val.find('\'', i + 1);
            if (closePos == std::string_view::npos) break;
            out.push_back(WinUtils::utf8ToWstring(std::string(val.substr(i + 1, closePos - (i + 1)))));
            i = closePos + 1;
            continue;
        }
        ++i;
    }
    return out;
}

inline bool parseNonNegativeIntA(std::string_view val, int& outInt) noexcept {
    val = trimViewA(val);
    if (val.empty()) return false;
    int acc = 0;
    for (char ch : val) {
        if (ch == '_') continue;
        if (ch < '0' || ch > '9') return false;
        if (acc > 100000) return false;
        acc = acc * 10 + (ch - '0');
    }
    outInt = acc;
    return true;
}

inline bool isSeparatorOnlyBreadcrumbToken(std::wstring_view tok) noexcept {
    if (tok.empty()) return true;
    for (wchar_t ch : tok) {
        if (std::iswspace(ch)) continue;
        if (ch == L'>' || ch == L'/' || ch == L'\\' || ch == L'\u203A' || ch == L'\u00BB' ||
            ch == L'\u2192' || ch == L'\u25B8' || ch == L'\u25B6' || ch == L'|' || ch == L'\u2022') {
            continue;
        }
        return false;
    }
    return true;
}

inline bool isSafePathSegmentName(std::wstring_view seg) noexcept {
    if (seg.empty() || seg.size() > 240) return false;
    if (seg == L"." || seg == L"..") return false;
    for (wchar_t ch : seg) {
        if (ch < 32 || ch == L'<' || ch == L'>' || ch == L':' || ch == L'"' ||
            ch == L'/' || ch == L'\\' || ch == L'|' || ch == L'?' || ch == L'*') {
            return false;
        }
    }
    return true;
}

inline std::wstring extractDriveRootFromTokenW(std::wstring_view rawTok) {
    const std::wstring tok = trimW(stripBidiChars(rawTok));
    if (tok.size() < 2) return {};

    // 检查 UNC 根（如 "\\server\share"）
    if (tok.size() >= 5 && tok[0] == L'\\' && tok[1] == L'\\' && tok[2] != L'\\' && tok[2] != L'?') {
        const size_t shareSlash = tok.find(L'\\', 2);
        if (shareSlash != std::wstring::npos && shareSlash + 1 < tok.size()) {
            std::wstring unc = tok;
            while (unc.size() > 2 && unc.back() == L'\\') unc.pop_back();
            return unc;
        }
    }

    // 匹配 "C:"、"C:\"、"Local Disk (C:)"、"本地磁盘 (D:)"、"(E:)" 等盘符根
    for (size_t i = 0; i + 1 < tok.size(); ++i) {
        if (std::iswalpha(tok[i]) && tok[i + 1] == L':') {
            const bool validPrev = (i == 0) ||
                (!std::iswalnum(tok[i - 1]) && tok[i - 1] != L'_' && tok[i - 1] != L':');
            const bool validNext = (i + 2 == tok.size()) ||
                tok[i + 2] == L'\\' || tok[i + 2] == L'/' || tok[i + 2] == L')' ||
                tok[i + 2] == L']' || tok[i + 2] == L'\xFF09' || std::iswspace(tok[i + 2]);
            if (validPrev && validNext) {
                // 若后跟真实子目录内容（如 "C:\repo"），应交给完整路径解析而非仅截断为根
                if (i + 3 < tok.size() && (tok[i + 2] == L'\\' || tok[i + 2] == L'/') &&
                    !std::iswspace(tok[i + 3]) && tok[i + 3] != L')' && tok[i + 3] != L']') {
                    return {};
                }
                std::wstring root;
                root.push_back(static_cast<wchar_t>(std::towupper(tok[i])));
                root.push_back(L':');
                root.push_back(L'\\');
                return root;
            }
        }
    }
    return {};
}

}  // namespace rustyfiles_detail

// ── 进程与窗口识别 (SSOT) ────────────────────────────────────────────────────

/// 判定进程名或完整可执行文件路径是否属于 RustyFiles（大小写无关，零 I/O）
inline bool isRustyFilesProcessNameW(std::wstring_view processNameOrPath) noexcept {
    if (processNameOrPath.empty()) return false;
    const size_t sep = processNameOrPath.find_last_of(L"\\/");
    const std::wstring_view base = (sep == std::wstring_view::npos)
        ? processNameOrPath
        : processNameOrPath.substr(sep + 1);
    return rustyfiles_detail::equalsIgnoreCaseW(base, L"rustyfiles.exe");
}

/// UTF-8 进程名判定重载（供 ActiveFolderDetector.cpp 等 UTF-8 路径复用）
inline bool isRustyFilesProcessNameUtf8(std::string_view processNameOrPath) noexcept {
    if (processNameOrPath.empty()) return false;
    const size_t sep = processNameOrPath.find_last_of("\\/");
    const std::string_view base = (sep == std::string_view::npos)
        ? processNameOrPath
        : processNameOrPath.substr(sep + 1);
    return rustyfiles_detail::equalsIgnoreCaseA(base, "rustyfiles.exe");
}

/// 判定顶层窗口是否为 RustyFiles 主窗口（自动归约顶层并排除 #32770 系统弹窗）
inline bool isRustyFilesWindow(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return false;
    HWND root = GetAncestor(hwnd, GA_ROOT);
    if (!root || !IsWindow(root)) root = hwnd;
    wchar_t cls[64]{};
    const int clsLen = GetClassNameW(root, cls, static_cast<int>(std::size(cls)));
    if (clsLen > 0 && std::wstring_view(cls, static_cast<size_t>(clsLen)) == L"#32770") {
        return false;
    }
    try {
        const std::string proc = WinUtils::getProcessNameFromWindow(root);
        return isRustyFilesProcessNameUtf8(proc);
    } catch (...) {
        return false;
    }
}

// ── 路径规范化与存在性校验 ────────────────────────────────────────────────────

/// 校验目录真实存在（UNC 路径不执行阻塞网络 I/O 直接放行合法格式）
inline bool isRustyFilesDirectoryExistingW(std::wstring_view normalizedPath) noexcept {
    if (normalizedPath.empty()) return false;
    if (normalizedPath.size() >= 5 && normalizedPath[0] == L'\\' && normalizedPath[1] == L'\\' &&
        normalizedPath[2] != L'\\') {
        const size_t shareSep = normalizedPath.find(L'\\', 2);
        return shareSep != std::wstring_view::npos && shareSep + 1 < normalizedPath.size();
    }
    if (normalizedPath.size() < MAX_PATH) {
        wchar_t stackBuf[MAX_PATH]{};
        std::memcpy(stackBuf, normalizedPath.data(), normalizedPath.size() * sizeof(wchar_t));
        const DWORD attrs = GetFileAttributesW(stackBuf);
        return attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0;
    }
    try {
        const std::wstring owned(normalizedPath);
        const DWORD attrs = GetFileAttributesW(owned.c_str());
        return attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0;
    } catch (...) {
        return false;
    }
}

/// 将任意目录文本（含 file:/// URI、长路径 \\?\ 前缀、正斜杠）规范化为标准 Windows 绝对路径
inline std::wstring normalizeRustyFilesDirectoryW(std::wstring_view rawPath) {
    std::wstring s = rustyfiles_detail::trimW(rustyfiles_detail::stripBidiChars(rawPath));
    if (s.size() >= 2 && s.front() == L'"' && s.back() == L'"') {
        s = rustyfiles_detail::trimW(std::wstring_view(s).substr(1, s.size() - 2));
    }
    if (s.empty()) return {};

    if (rustyfiles_detail::startsWithFileSchemeW(s)) {
        s = rustyfiles_detail::decodeFileUriToPathW(s);
        if (s.empty()) return {};
    }

    for (wchar_t& ch : s) {
        if (ch == L'/') ch = L'\\';
    }

    if (s.size() > 8 && rustyfiles_detail::equalsIgnoreCaseW(std::wstring_view(s).substr(0, 8), L"\\\\?\\UNC\\")) {
        s = L"\\\\" + s.substr(8);
    } else if (s.size() > 4 && s.compare(0, 4, L"\\\\?\\") == 0) {
        s.erase(0, 4);
    }

    // 折叠内部重复反斜杠（保留 UNC 开头 \\）
    if (s.size() >= 2) {
        std::wstring collapsed;
        collapsed.reserve(s.size());
        const bool isUncPrefix = (s[0] == L'\\' && s[1] == L'\\');
        size_t i = 0;
        if (isUncPrefix) {
            collapsed.append(L"\\\\");
            i = 2;
        }
        for (; i < s.size(); ++i) {
            if (s[i] == L'\\' && !collapsed.empty() && collapsed.back() == L'\\') {
                continue;
            }
            collapsed.push_back(s[i]);
        }
        s = std::move(collapsed);
    }

    const bool isDrive = s.size() >= 2 && std::iswalpha(s[0]) && s[1] == L':';
    const bool isUnc = s.size() >= 5 && s[0] == L'\\' && s[1] == L'\\' && s[2] != L'\\';
    if (!isDrive && !isUnc) return {};

    if (isDrive) {
        s[0] = static_cast<wchar_t>(std::towupper(s[0]));
        if (s.size() == 2) {
            s.push_back(L'\\');
        } else if (s[2] != L'\\') {
            return {};
        }
        while (s.size() > 3 && s.back() == L'\\') {
            s.pop_back();
        }
    } else {
        while (s.size() > 2 && s.back() == L'\\') {
            s.pop_back();
        }
        const size_t shareSep = s.find(L'\\', 2);
        if (shareSep == std::wstring::npos || shareSep + 1 >= s.size()) {
            return {};
        }
    }

    for (size_t i = 0; i < s.size(); ++i) {
        const wchar_t ch = s[i];
        if (ch < 32 || ch == L'"' || ch == L'*' || ch == L'?' || ch == L'<' || ch == L'>' || ch == L'|') {
            return {};
        }
        if (ch == L':' && !(isDrive && i == 1)) {
            return {};
        }
    }
    return s;
}

/// 提取已规范化目录路径的末级名称（盘符根目录 "C:\\" 返回 "C:"）
inline std::wstring extractLastPathComponentW(std::wstring_view normalizedDir) {
    if (normalizedDir.empty()) return {};
    if (normalizedDir.size() == 3 && std::iswalpha(normalizedDir[0]) &&
        normalizedDir[1] == L':' && normalizedDir[2] == L'\\') {
        return std::wstring(normalizedDir.substr(0, 2));
    }
    while (normalizedDir.size() > 3 && normalizedDir.back() == L'\\') {
        normalizedDir.remove_suffix(1);
    }
    const size_t sep = normalizedDir.find_last_of(L'\\');
    if (sep == std::wstring_view::npos || sep + 1 >= normalizedDir.size()) {
        return std::wstring(normalizedDir);
    }
    return std::wstring(normalizedDir.substr(sep + 1));
}

// ── 通道 1：窗口标题完整路径提取 & 文件夹名消歧提示提取 ───────────────────────

/// 从窗口标题提取完整目录路径（支持前后缀装饰、括号路径、盘符相对样式、~/主目录展开、UNC、file:///；可选校验目录存在）
inline std::wstring extractFullDirectoryPathFromTitleW(
    std::wstring_view rawTitle,
    bool verifyExists = true,
    std::wstring_view userHomeDirOverride = L"") {
    if (rawTitle.empty()) return {};
    const std::wstring text = rustyfiles_detail::stripBidiChars(rawTitle);

    auto scanCandidateEnd = [&](size_t startPos) -> size_t {
        size_t end = startPos;
        while (end < text.size()) {
            const wchar_t ch = text[end];
            if (ch == L'*' || ch == L'?' || ch == L'>' || ch == L'<' || ch == L'|' || ch == L'"' ||
                ch == L'\r' || ch == L'\n') {
                break;
            }
            if (rustyfiles_detail::isTitleSeparatorAt(text, end)) {
                break;
            }
            ++end;
        }
        return end;
    };

    auto finalizeCandidate = [&](std::wstring candidate, wchar_t prevChar) -> std::wstring {
        while (!candidate.empty() && std::iswspace(candidate.back())) {
            candidate.pop_back();
        }
        if (prevChar != L'\0') {
            rustyfiles_detail::stripUnmatchedClosingDelimiter(candidate, prevChar);
        }
        const std::wstring norm = normalizeRustyFilesDirectoryW(candidate);
        if (norm.empty()) return {};
        if (verifyExists && !isRustyFilesDirectoryExistingW(norm)) return {};
        return norm;
    };

    // 1. file:/// URI 优先识别
    for (size_t i = 0; i + 7 < text.size(); ++i) {
        if (rustyfiles_detail::startsWithFileSchemeW(std::wstring_view(text).substr(i))) {
            const size_t end = scanCandidateEnd(i + 7);
            const std::wstring hit = finalizeCandidate(text.substr(i, end - i), i > 0 ? text[i - 1] : L'\0');
            if (!hit.empty()) return hit;
        }
    }

    // 2. 本地盘符路径（兼容 C:\foo - RustyFiles、RustyFiles - D:\work、(C:\foo)、Program Files (x86)）
    for (size_t i = 0; i + 2 < text.size(); ++i) {
        if (std::iswalpha(text[i]) && text[i + 1] == L':' && (text[i + 2] == L'\\' || text[i + 2] == L'/')) {
            if (i > 0 && (std::iswalnum(text[i - 1]) || text[i - 1] == L'_')) {
                continue;
            }
            const size_t end = scanCandidateEnd(i + 3);
            const std::wstring hit = finalizeCandidate(text.substr(i, end - i), i > 0 ? text[i - 1] : L'\0');
            if (!hit.empty()) return hit;
        }
    }

    // 3. UNC 共享路径（如 \\server\share\dir - RustyFiles 或 (\\server\share\dir)）
    for (size_t i = 0; i + 4 < text.size(); ++i) {
        if (text[i] == L'\\' && text[i + 1] == L'\\' && text[i + 2] != L'\\' && text[i + 2] != L'?' &&
            !std::iswspace(text[i + 2])) {
            if (i > 0 && (text[i - 1] == L':' || text[i - 1] == L'\\' || std::iswalnum(text[i - 1]))) {
                continue;
            }
            const size_t end = scanCandidateEnd(i + 2);
            const std::wstring hit = finalizeCandidate(text.substr(i, end - i), i > 0 ? text[i - 1] : L'\0');
            if (!hit.empty()) return hit;
        }
    }

    // 4. 盘符相对样式（如 D:Projects\Demo - RustyFiles -> D:\Projects\Demo；须含至少一个路径分隔符以防误伤时间/协议）
    for (size_t i = 0; i + 3 < text.size(); ++i) {
        if (std::iswalpha(text[i]) && text[i + 1] == L':' &&
            text[i + 2] != L'\\' && text[i + 2] != L'/' && text[i + 2] != L':' && !std::iswspace(text[i + 2])) {
            if (i > 0 && (std::iswalnum(text[i - 1]) || text[i - 1] == L'_' || text[i - 1] == L':')) {
                continue;
            }
            const size_t end = scanCandidateEnd(i + 2);
            const std::wstring_view body = std::wstring_view(text).substr(i + 2, end - (i + 2));
            if (body.find(L'\\') == std::wstring_view::npos && body.find(L'/') == std::wstring_view::npos) {
                continue;
            }
            std::wstring rewritten;
            rewritten.reserve(body.size() + 3);
            rewritten.push_back(text[i]);
            rewritten.push_back(L':');
            rewritten.push_back(L'\\');
            rewritten.append(body);
            const std::wstring hit = finalizeCandidate(std::move(rewritten), i > 0 ? text[i - 1] : L'\0');
            if (!hit.empty()) return hit;
        }
    }

    // 5. 用户主目录缩写（如 ~/Projects/Demo · RustyFiles 或 ~\Documents）
    for (size_t i = 0; i + 1 < text.size(); ++i) {
        if (text[i] == L'~' && (text[i + 1] == L'\\' || text[i + 1] == L'/')) {
            if (i > 0 && (std::iswalnum(text[i - 1]) || text[i - 1] == L'_' || text[i - 1] == L'\\' || text[i - 1] == L'/')) {
                continue;
            }
            std::wstring home = userHomeDirOverride.empty()
                ? rustyfiles_detail::readEnvVarW(L"USERPROFILE")
                : std::wstring(userHomeDirOverride);
            home = normalizeRustyFilesDirectoryW(home);
            if (!home.empty()) {
                const size_t end = scanCandidateEnd(i + 2);
                std::wstring expanded = home;
                if (expanded.back() != L'\\') expanded.push_back(L'\\');
                expanded.append(text.substr(i + 2, end - (i + 2)));
                const std::wstring hit = finalizeCandidate(std::move(expanded), i > 0 ? text[i - 1] : L'\0');
                if (!hit.empty()) return hit;
            }
        }
    }

    // 6. 独立盘符根兜底（如 "D: - RustyFiles" 或 "Local Disk (D:) | RustyFiles" -> "D:\"）
    {
        size_t segStart = 0;
        auto checkSegment = [&](std::wstring_view seg) -> std::wstring {
            const std::wstring driveRoot = rustyfiles_detail::extractDriveRootFromTokenW(seg);
            if (driveRoot.empty()) return {};
            const std::wstring norm = normalizeRustyFilesDirectoryW(driveRoot);
            if (norm.empty()) return {};
            if (verifyExists && !isRustyFilesDirectoryExistingW(norm)) return {};
            return norm;
        };
        for (size_t i = 0; i < text.size(); ++i) {
            if (rustyfiles_detail::isTitleSeparatorAt(text, i)) {
                const std::wstring hit = checkSegment(std::wstring_view(text).substr(segStart, i - segStart));
                if (!hit.empty()) return hit;
                i += 2;
                segStart = i + 1;
            } else if (rustyfiles_detail::isTightTitleDelimiterChar(text[i])) {
                const std::wstring hit = checkSegment(std::wstring_view(text).substr(segStart, i - segStart));
                if (!hit.empty()) return hit;
                segStart = i + 1;
            }
        }
        const std::wstring hit = checkSegment(std::wstring_view(text).substr(segStart));
        if (!hit.empty()) return hit;
    }

    return {};
}

/// 当窗口标题不含完整路径时，按多标签与常见分隔符（- / — / – / | / · / •）拆出全部非品牌目录名提示段
inline std::vector<std::wstring> extractFolderNameHintsFromTitleW(std::wstring_view rawTitle) {
    std::vector<std::wstring> hints;
    const std::wstring cleaned = rustyfiles_detail::trimW(rustyfiles_detail::stripBidiChars(rawTitle));
    if (cleaned.empty()) return hints;

    auto isAppBrandSegment = [](std::wstring_view seg) noexcept -> bool {
        const std::wstring_view t = rustyfiles_detail::trimViewW(seg);
        return t.empty() ||
               rustyfiles_detail::equalsIgnoreCaseW(t, L"RustyFiles") ||
               rustyfiles_detail::equalsIgnoreCaseW(t, L"Rusty Files");
    };

    auto pushSeg = [&](std::wstring_view seg) {
        const std::wstring trimmed = rustyfiles_detail::trimW(seg);
        if (isAppBrandSegment(trimmed)) return;
        for (const auto& existing : hints) {
            if (rustyfiles_detail::equalsIgnoreCaseW(existing, trimmed)) return;
        }
        hints.push_back(trimmed);
    };

    size_t segStart = 0;
    for (size_t i = 0; i < cleaned.size(); ++i) {
        if (rustyfiles_detail::isTitleSeparatorAt(cleaned, i)) {
            pushSeg(std::wstring_view(cleaned).substr(segStart, i - segStart));
            i += 2;
            segStart = i + 1;
        } else if (rustyfiles_detail::isTightTitleDelimiterChar(cleaned[i])) {
            pushSeg(std::wstring_view(cleaned).substr(segStart, i - segStart));
            segStart = i + 1;
        }
    }
    pushSeg(std::wstring_view(cleaned).substr(segStart));
    return hints;
}

/// 当窗口标题不含完整路径时，提取首个用于多标签消歧的文件夹名提示（如 "Tools3000 - RustyFiles" -> "Tools3000"）
inline std::wstring extractFolderNameHintFromTitleW(std::wstring_view rawTitle) {
    const auto hints = extractFolderNameHintsFromTitleW(rawTitle);
    return hints.empty() ? std::wstring{} : hints.front();
}

/// 判断规范化目录路径是否与多级相对路径提示尾缀对齐（如 "D:\Projects\Demo" 匹配 "Projects\Demo"）
inline bool doesFolderPathMatchRelativeSuffixW(
    std::wstring_view normalizedDir,
    std::wstring_view rawRelativeHint) {
    if (normalizedDir.empty() || rawRelativeHint.empty()) return false;
    std::wstring suffix = rustyfiles_detail::trimW(rustyfiles_detail::stripBidiChars(rawRelativeHint));
    for (wchar_t& ch : suffix) {
        if (ch == L'/') ch = L'\\';
    }
    while (!suffix.empty() && suffix.front() == L'\\') suffix.erase(suffix.begin());
    while (!suffix.empty() && suffix.back() == L'\\') suffix.pop_back();
    if (suffix.empty() || suffix.find(L'\\') == std::wstring::npos) {
        return false;
    }

    std::wstring dir(normalizedDir);
    while (dir.size() > 3 && dir.back() == L'\\') dir.pop_back();
    if (dir.size() < suffix.size()) return false;
    const size_t offset = dir.size() - suffix.size();
    if (offset > 0 && dir[offset - 1] != L'\\') {
        return false;
    }
    return rustyfiles_detail::equalsIgnoreCaseW(std::wstring_view(dir).substr(offset), suffix);
}

/// 判断候选目录路径的末级目录名、多级尾缀或盘符是否与标题文件夹名提示精确匹配（大小写无关）
inline bool doesFolderPathMatchTitleHintW(
    std::wstring_view normalizedDir,
    std::wstring_view titleFolderHint) {
    if (normalizedDir.empty() || titleFolderHint.empty()) return false;
    const std::wstring hint = rustyfiles_detail::trimW(titleFolderHint);
    if (hint.empty()) return false;

    if (doesFolderPathMatchRelativeSuffixW(normalizedDir, hint)) {
        return true;
    }

    const std::wstring leaf = extractLastPathComponentW(normalizedDir);
    if (rustyfiles_detail::equalsIgnoreCaseW(leaf, hint)) {
        return true;
    }

    // 若候选是根目录 "C:\\"，兼容标题为 "C:\\"、"C:"、"Local Disk (C:)"、"本地磁盘 (C:)" 等形式
    if (normalizedDir.size() == 3 && std::iswalpha(normalizedDir[0]) &&
        normalizedDir[1] == L':' && normalizedDir[2] == L'\\') {
        const std::wstring hintDriveRoot = rustyfiles_detail::extractDriveRootFromTokenW(hint);
        if (!hintDriveRoot.empty() && rustyfiles_detail::equalsIgnoreCaseW(hintDriveRoot, normalizedDir)) {
            return true;
        }
    }
    return false;
}

/// 纯函数：将窗口标题中的目录名/相对路径提示与最近历史目录列表反查匹配（多级尾缀优先，其次按历史新近顺序命中）
inline std::wstring matchFolderNameHintAgainstHistoryW(
    std::wstring_view rawTitle,
    const std::vector<std::wstring>& historyDirs,
    bool verifyExists = false) {
    if (rawTitle.empty() || historyDirs.empty()) return {};
    const auto hints = extractFolderNameHintsFromTitleW(rawTitle);
    if (hints.empty()) return {};

    std::vector<std::wstring> validDirs;
    validDirs.reserve(historyDirs.size());
    for (const auto& rawDir : historyDirs) {
        const std::wstring norm = normalizeRustyFilesDirectoryW(rawDir);
        if (norm.empty()) continue;
        if (verifyExists && !isRustyFilesDirectoryExistingW(norm)) continue;
        rustyfiles_detail::appendUniquePathW(validDirs, norm);
    }
    if (validDirs.empty()) return {};

    // 第一轮：优先使用含路径分隔符的多级相对提示（如 "Projects\Demo"）做精确尾缀消歧
    for (const auto& hint : hints) {
        if (hint.find(L'\\') == std::wstring::npos && hint.find(L'/') == std::wstring::npos) {
            continue;
        }
        for (const auto& dir : validDirs) {
            if (doesFolderPathMatchRelativeSuffixW(dir, hint)) {
                return dir;
            }
        }
    }

    // 第二轮：按多标签提示段顺序执行末级目录名/盘符匹配
    for (const auto& hint : hints) {
        for (const auto& dir : validDirs) {
            if (doesFolderPathMatchTitleHintW(dir, hint)) {
                return dir;
            }
        }
    }
    return {};
}

// ── 通道 2：多格式会话/状态文件解析器（纯文本 / JSON / TOML）与标题消歧 ────────

/// 解析纯文本状态文件（如 active_folder.txt / active_path.txt）
inline RustyFilesParsedState parseRustyFilesPlainTextState(
    std::string_view rawBytes,
    bool isOpenProtocolFile = false) {
    RustyFilesParsedState state{};
    state.isExplicitOpenProtocolFile = isOpenProtocolFile;
    if (rawBytes.empty() || rawBytes.size() > kRustyFilesMaxSessionFileBytes) {
        return state;
    }

    const std::wstring content = rustyfiles_detail::decodeBytesToWide(rawBytes);
    size_t pos = 0;
    while (pos < content.size()) {
        size_t eol = content.find_first_of(L"\r\n", pos);
        if (eol == std::wstring::npos) eol = content.size();
        const std::wstring line = rustyfiles_detail::trimW(std::wstring_view(content).substr(pos, eol - pos));
        pos = eol;
        while (pos < content.size() && (content[pos] == L'\r' || content[pos] == L'\n')) ++pos;

        if (line.empty() || line[0] == L'#' || line[0] == L';') continue;
        std::wstring value = line;
        const size_t eqPos = line.find(L'=');
        if (eqPos != std::wstring::npos && eqPos > 0) {
            const std::wstring maybePath = normalizeRustyFilesDirectoryW(line);
            if (maybePath.empty()) {
                value = rustyfiles_detail::trimW(std::wstring_view(line).substr(eqPos + 1));
            }
        }
        std::wstring norm = normalizeRustyFilesDirectoryW(value);
        if (norm.empty()) {
            norm = extractFullDirectoryPathFromTitleW(value, /*verifyExists=*/false);
        }
        if (!norm.empty()) {
            if (state.explicitActivePathW.empty()) {
                state.explicitActivePathW = norm;
            }
            rustyfiles_detail::appendUniquePathW(state.allCandidatePathsW, norm);
        }
    }
    return state;
}

namespace rustyfiles_detail {

inline std::wstring extractDirectPathFromJsonObject(const nlohmann::json& obj) {
    if (!obj.is_object()) return {};
    static constexpr const char* kOrderedKeys[] = {
        "active_path", "activePath", "active_folder", "activeFolder",
        "current_path", "currentPath", "current_dir", "currentDir",
        "path", "dir", "directory", "folder", "cwd", "location", "url", "uri"
    };
    for (const char* key : kOrderedKeys) {
        auto it = obj.find(key);
        if (it != obj.end() && it->is_string()) {
            const std::wstring norm = normalizeRustyFilesDirectoryW(WinUtils::utf8ToWstring(it->get<std::string>()));
            if (!norm.empty()) return norm;
        }
    }
    return {};
}

inline bool isJsonObjectMarkedActive(const nlohmann::json& obj) {
    if (!obj.is_object()) return false;
    for (auto it = obj.begin(); it != obj.end(); ++it) {
        if (it.value().is_boolean() && it.value().get<bool>()) {
            const std::string kLower = toLowerA(it.key());
            if (isActiveBoolFlagKeyA(kLower)) {
                return true;
            }
        }
    }
    return false;
}

inline void walkRustyFilesJsonNode(
    const nlohmann::json& node,
    std::string_view parentKeyLower,
    int depth,
    bool inActiveBranch,
    RustyFilesParsedState& out) {
    if (depth > kRustyFilesMaxJsonDepth) return;

    if (node.is_string()) {
        if (isDisallowedNonFolderKeyA(parentKeyLower)) return;
        const std::wstring norm = normalizeRustyFilesDirectoryW(WinUtils::utf8ToWstring(node.get<std::string>()));
        if (norm.empty()) return;
        if (isExplicitActivePathKeyA(parentKeyLower) && out.explicitActivePathW.empty()) {
            out.explicitActivePathW = norm;
        } else if (isLastVisitedPathKeyA(parentKeyLower) && out.lastVisitedPathW.empty()) {
            out.lastVisitedPathW = norm;
        }
        if (isHistoryOrBookmarkKeyA(parentKeyLower)) {
            appendUniquePathW(out.historyAndBookmarkPathsW, norm);
        } else {
            appendUniquePathW(out.allCandidatePathsW, norm);
        }
        return;
    }

    if (node.is_array()) {
        for (const auto& item : node) {
            walkRustyFilesJsonNode(item, parentKeyLower, depth + 1, inActiveBranch, out);
        }
        return;
    }

    if (!node.is_object()) return;

    const bool selfActive = isJsonObjectMarkedActive(node);
    const std::wstring selfPath = extractDirectPathFromJsonObject(node);
    if (selfActive && !selfPath.empty() && out.explicitActivePathW.empty()) {
        out.explicitActivePathW = selfPath;
    }

    // 先检查本层是否存在显式活动路径键与活动索引键
    int localActiveTab = -1;
    int localActivePane = -1;
    for (auto it = node.begin(); it != node.end(); ++it) {
        const std::string kLower = toLowerA(it.key());
        if (it.value().is_string() && isExplicitActivePathKeyA(kLower)) {
            const std::wstring norm = normalizeRustyFilesDirectoryW(WinUtils::utf8ToWstring(it.value().get<std::string>()));
            if (!norm.empty()) {
                if (out.explicitActivePathW.empty() && inActiveBranch) {
                    out.explicitActivePathW = norm;
                }
                appendUniquePathW(out.allCandidatePathsW, norm);
            }
        } else if (it.value().is_string() && isLastVisitedPathKeyA(kLower)) {
            const std::wstring norm = normalizeRustyFilesDirectoryW(WinUtils::utf8ToWstring(it.value().get<std::string>()));
            if (!norm.empty()) {
                if (out.lastVisitedPathW.empty() && inActiveBranch) {
                    out.lastVisitedPathW = norm;
                }
                appendUniquePathW(out.allCandidatePathsW, norm);
            }
        } else if (it.value().is_number_integer()) {
            const int64_t idx = it.value().get<int64_t>();
            if (idx >= 0 && idx < 4096) {
                if (kLower == "active_pane" || kLower == "activepane" || kLower == "focused_pane" || kLower == "focusedpane") {
                    localActivePane = static_cast<int>(idx);
                } else if (isActiveTabIndexKeyA(kLower)) {
                    localActiveTab = static_cast<int>(idx);
                }
            }
        }
    }

    // 处理 tabs / open_tabs 数组（按顺序保留标签页索引，并结合 active_tab 锁定活动项）
    for (auto it = node.begin(); it != node.end(); ++it) {
        const std::string kLower = toLowerA(it.key());
        if (!isTabsArrayKeyA(kLower) || !it.value().is_array()) continue;

        std::vector<std::wstring> localTabs;
        localTabs.reserve(it.value().size());
        for (size_t idx = 0; idx < it.value().size(); ++idx) {
            const auto& tabItem = it.value()[idx];
            std::wstring tabPath;
            bool tabMarkedActive = false;
            if (tabItem.is_string()) {
                tabPath = normalizeRustyFilesDirectoryW(WinUtils::utf8ToWstring(tabItem.get<std::string>()));
            } else if (tabItem.is_object()) {
                tabPath = extractDirectPathFromJsonObject(tabItem);
                tabMarkedActive = isJsonObjectMarkedActive(tabItem);
            }
            localTabs.push_back(tabPath);
            if (!tabPath.empty()) {
                appendUniquePathW(out.tabPathsW, tabPath);
                appendUniquePathW(out.allCandidatePathsW, tabPath);
                if (tabMarkedActive && inActiveBranch && out.explicitActivePathW.empty()) {
                    out.explicitActivePathW = tabPath;
                }
            }
        }
        if (inActiveBranch && localActiveTab >= 0 &&
            static_cast<size_t>(localActiveTab) < localTabs.size() &&
            !localTabs[static_cast<size_t>(localActiveTab)].empty()) {
            if (out.activeTabIndex < 0) {
                out.activeTabIndex = localActiveTab;
            }
            if (out.explicitActivePathW.empty()) {
                out.explicitActivePathW = localTabs[static_cast<size_t>(localActiveTab)];
            }
        } else if (inActiveBranch && out.activeTabIndex < 0 && localActiveTab >= 0) {
            out.activeTabIndex = localActiveTab;
        }
    }

    // 处理 panes / windows 数组：优先递归活动索引项，确保活动分支先写入 explicitActivePathW
    for (auto it = node.begin(); it != node.end(); ++it) {
        const std::string kLower = toLowerA(it.key());
        if ((kLower == "panes" || kLower == "windows") && it.value().is_array()) {
            const auto& arr = it.value();
            const int preferredIdx = (kLower == "panes") ? localActivePane : -1;
            if (preferredIdx >= 0 && static_cast<size_t>(preferredIdx) < arr.size()) {
                walkRustyFilesJsonNode(arr[static_cast<size_t>(preferredIdx)], kLower, depth + 1, inActiveBranch, out);
            }
            for (size_t i = 0; i < arr.size(); ++i) {
                if (static_cast<int>(i) == preferredIdx) continue;
                const bool branchActive = inActiveBranch && (preferredIdx < 0);
                walkRustyFilesJsonNode(arr[i], kLower, depth + 1, branchActive, out);
            }
        }
    }

    // 常规遍历其他键（跳过已黑名单过滤的非目录键）
    for (auto it = node.begin(); it != node.end(); ++it) {
        const std::string kLower = toLowerA(it.key());
        if (isDisallowedNonFolderKeyA(kLower)) continue;
        if (isTabsArrayKeyA(kLower) || kLower == "panes" || kLower == "windows") continue;
        walkRustyFilesJsonNode(it.value(), kLower, depth + 1, inActiveBranch, out);
    }
}

}  // namespace rustyfiles_detail

/// 解析 JSON / JSONC 会话或状态文件（容忍注释、零异常开销、严格深度上限）
inline RustyFilesParsedState parseRustyFilesJsonState(
    std::string_view rawBytes,
    bool isOpenProtocolFile = false) {
    RustyFilesParsedState state{};
    state.isExplicitOpenProtocolFile = isOpenProtocolFile;
    if (rawBytes.empty() || rawBytes.size() > kRustyFilesMaxSessionFileBytes) {
        return state;
    }

    const std::string utf8 = rustyfiles_detail::decodeBytesToUtf8(rawBytes);
    if (utf8.empty()) return state;

    nlohmann::json doc = nlohmann::json::parse(
        utf8, /*cb=*/nullptr, /*allow_exceptions=*/false, /*ignore_comments=*/true);
    if (doc.is_discarded()) {
        return state;
    }
    rustyfiles_detail::walkRustyFilesJsonNode(doc, "", 0, true, state);
    return state;
}

/// 零外部依赖健壮 TOML 解析器（支持 settings.toml / session.toml / [[tabs]] / [[sessions]] / [[bookmarks]] / [[recent]] / 点号键 / 内联表 / 多行数组）
inline RustyFilesParsedState parseRustyFilesTomlState(
    std::string_view rawBytes,
    bool isOpenProtocolFile = false) {
    RustyFilesParsedState state{};
    state.isExplicitOpenProtocolFile = isOpenProtocolFile;
    if (rawBytes.empty() || rawBytes.size() > kRustyFilesMaxSessionFileBytes) {
        return state;
    }

    const std::string utf8 = rustyfiles_detail::decodeBytesToUtf8(rawBytes);
    if (utf8.empty()) return state;

    enum class TomlTableRole : uint8_t {
        General = 0,
        TabOrSessionArray = 1,
        HistoryOrBookmarkSection = 2,
    };

    TomlTableRole currentRole = TomlTableRole::General;
    bool currentTabMarkedActive = false;
    std::wstring currentTabPath;
    std::string pendingArrayKey;
    std::string pendingArrayAccum;
    int bracketDepth = 0;

    auto flushTabTable = [&]() {
        if (currentRole != TomlTableRole::TabOrSessionArray) return;
        if (!currentTabPath.empty()) {
            rustyfiles_detail::appendUniquePathW(state.tabPathsW, currentTabPath);
            rustyfiles_detail::appendUniquePathW(state.allCandidatePathsW, currentTabPath);
            if (currentTabMarkedActive && state.explicitActivePathW.empty()) {
                state.explicitActivePathW = currentTabPath;
            }
        }
        currentTabPath.clear();
        currentTabMarkedActive = false;
    };

    auto recordPathForSemanticKey = [&](const std::string& leafKeyLower,
                                        bool treatAsTabArray,
                                        bool treatAsHistory,
                                        bool inlineMarkedActive,
                                        const std::wstring& norm) {
        if (norm.empty()) return;
        if (currentRole == TomlTableRole::TabOrSessionArray &&
            (rustyfiles_detail::isGenericPathKeyA(leafKeyLower) ||
             rustyfiles_detail::isExplicitActivePathKeyA(leafKeyLower) ||
             rustyfiles_detail::isLastVisitedPathKeyA(leafKeyLower))) {
            if (currentTabPath.empty()) {
                currentTabPath = norm;
            }
        }
        if ((rustyfiles_detail::isExplicitActivePathKeyA(leafKeyLower) || inlineMarkedActive) &&
            state.explicitActivePathW.empty()) {
            state.explicitActivePathW = norm;
        } else if (rustyfiles_detail::isLastVisitedPathKeyA(leafKeyLower) &&
                   state.lastVisitedPathW.empty()) {
            state.lastVisitedPathW = norm;
        }

        if (treatAsTabArray) {
            rustyfiles_detail::appendUniquePathW(state.tabPathsW, norm);
            rustyfiles_detail::appendUniquePathW(state.allCandidatePathsW, norm);
        } else if (treatAsHistory || currentRole == TomlTableRole::HistoryOrBookmarkSection) {
            rustyfiles_detail::appendUniquePathW(state.historyAndBookmarkPathsW, norm);
        } else {
            rustyfiles_detail::appendUniquePathW(state.allCandidatePathsW, norm);
        }
    };

    auto parseInlineTable = [&](std::string_view inlineTbl, bool isTabContainer, bool isHistoryContainer) {
        bool tblActive = false;
        std::vector<std::pair<std::string, std::wstring>> extractedPairs;

        // 按顶层逗号切分内联表成员（尊重单双引号与嵌套括号）
        size_t itemStart = 0;
        bool inDouble = false;
        bool inSingle = false;
        bool esc = false;
        int subBracket = 0;
        auto handleEntry = [&](std::string_view entryView) {
            const size_t eq = entryView.find('=');
            if (eq == std::string_view::npos || eq == 0) return;
            const std::string kLower = rustyfiles_detail::extractTomlLeafKeyLowerA(entryView.substr(0, eq));
            const std::string_view vPart = rustyfiles_detail::trimViewA(entryView.substr(eq + 1));
            if (kLower.empty() || vPart.empty() || rustyfiles_detail::isDisallowedNonFolderKeyA(kLower)) return;
            if (rustyfiles_detail::isActiveBoolFlagKeyA(kLower)) {
                if (rustyfiles_detail::equalsIgnoreCaseA(vPart, "true")) {
                    tblActive = true;
                }
                return;
            }
            const auto strs = rustyfiles_detail::extractTomlStringsFromValue(vPart);
            for (const auto& s : strs) {
                const std::wstring norm = normalizeRustyFilesDirectoryW(s);
                if (!norm.empty()) {
                    extractedPairs.emplace_back(kLower, norm);
                }
            }
        };

        for (size_t i = 0; i <= inlineTbl.size(); ++i) {
            const bool atEnd = (i == inlineTbl.size());
            const char ch = atEnd ? ',' : inlineTbl[i];
            if (!atEnd) {
                if (inDouble) {
                    if (esc) esc = false;
                    else if (ch == '\\') esc = true;
                    else if (ch == '"') inDouble = false;
                    continue;
                }
                if (inSingle) {
                    if (ch == '\'') inSingle = false;
                    continue;
                }
                if (ch == '"') { inDouble = true; continue; }
                if (ch == '\'') { inSingle = true; continue; }
                if (ch == '[' || ch == '{') { ++subBracket; continue; }
                if (ch == ']' || ch == '}') { if (subBracket > 0) --subBracket; continue; }
            }
            if ((atEnd || ch == ',') && subBracket == 0) {
                handleEntry(rustyfiles_detail::trimViewA(inlineTbl.substr(itemStart, i - itemStart)));
                itemStart = i + 1;
            }
        }

        for (const auto& [kLower, norm] : extractedPairs) {
            const bool entryIsTab = isTabContainer || rustyfiles_detail::isTabsArrayKeyA(kLower);
            const bool entryIsHist = isHistoryContainer || rustyfiles_detail::isHistoryOrBookmarkKeyA(kLower);
            recordPathForSemanticKey(kLower, entryIsTab, entryIsHist, tblActive && !entryIsHist, norm);
        }
    };

    auto processKeyValue = [&](std::string_view rawKey, std::string_view rawVal) {
        const std::string keyLower = rustyfiles_detail::extractTomlLeafKeyLowerA(rawKey);
        if (keyLower.empty() || rustyfiles_detail::isDisallowedNonFolderKeyA(keyLower)) return;
        const std::string_view val = rustyfiles_detail::trimViewA(rawVal);
        if (val.empty()) return;

        if (currentRole == TomlTableRole::TabOrSessionArray && rustyfiles_detail::isActiveBoolFlagKeyA(keyLower)) {
            if (rustyfiles_detail::equalsIgnoreCaseA(val, "true")) {
                currentTabMarkedActive = true;
            }
            return;
        }

        if (rustyfiles_detail::isActiveTabIndexKeyA(keyLower)) {
            int idx = -1;
            if (rustyfiles_detail::parseNonNegativeIntA(val, idx) && state.activeTabIndex < 0) {
                state.activeTabIndex = idx;
            }
            return;
        }

        const bool isTabArray = rustyfiles_detail::isTabsArrayKeyA(keyLower);
        const bool isHistoryKey = rustyfiles_detail::isHistoryOrBookmarkKeyA(keyLower);

        // 兼容内联表与内联表数组（如 session = { active_path = ... }、tabs = [{ path = '...', active = true }]、bookmarks = [{ name = '...', path = '...' }]）
        if (val.find('{') != std::string_view::npos) {
            size_t bracePos = 0;
            while ((bracePos = val.find('{', bracePos)) != std::string_view::npos) {
                const size_t closeBrace = val.find('}', bracePos + 1);
                if (closeBrace == std::string_view::npos) break;
                const std::string_view inlineTbl = val.substr(bracePos + 1, closeBrace - bracePos - 1);
                parseInlineTable(inlineTbl, isTabArray, isHistoryKey);
                bracePos = closeBrace + 1;
            }
            return;
        }

        const auto strs = rustyfiles_detail::extractTomlStringsFromValue(val);
        if (strs.empty()) return;
        for (const auto& rawStr : strs) {
            const std::wstring norm = normalizeRustyFilesDirectoryW(rawStr);
            if (norm.empty()) continue;
            recordPathForSemanticKey(keyLower, isTabArray, isHistoryKey, /*inlineMarkedActive=*/false, norm);
        }
    };

    auto countBracketDelta = [](std::string_view s) -> int {
        bool inDouble = false;
        bool inSingle = false;
        bool esc = false;
        int delta = 0;
        for (char ch : s) {
            if (inDouble) {
                if (esc) esc = false;
                else if (ch == '\\') esc = true;
                else if (ch == '"') inDouble = false;
            } else if (inSingle) {
                if (ch == '\'') inSingle = false;
            } else {
                if (ch == '"') inDouble = true;
                else if (ch == '\'') inSingle = true;
                else if (ch == '[') ++delta;
                else if (ch == ']') --delta;
            }
        }
        return delta;
    };

    auto classifyTableHeaderRole = [](std::string_view headerLower, bool isArrayTable) -> TomlTableRole {
        if (headerLower == "bookmarks" || headerLower == "recent" || headerLower == "recent_paths" ||
            headerLower == "history" || headerLower == "favorites" || headerLower == "favourites" ||
            headerLower == "pinned" || headerLower.ends_with(".bookmarks") ||
            headerLower.ends_with(".recent") || headerLower.ends_with(".history")) {
            return TomlTableRole::HistoryOrBookmarkSection;
        }
        if (isArrayTable &&
            (headerLower == "tabs" || headerLower == "open_tabs" || headerLower == "panes" ||
             headerLower == "sessions" || headerLower == "windows" ||
             headerLower.ends_with(".tabs") || headerLower.ends_with(".panes") ||
             headerLower.ends_with(".sessions"))) {
            return TomlTableRole::TabOrSessionArray;
        }
        return TomlTableRole::General;
    };

    size_t pos = 0;
    while (pos < utf8.size()) {
        size_t eol = utf8.find_first_of("\r\n", pos);
        if (eol == std::string::npos) eol = utf8.size();
        const std::string noComment = rustyfiles_detail::stripTomlCommentOutsideStrings(
            std::string_view(utf8).substr(pos, eol - pos));
        pos = eol;
        while (pos < utf8.size() && (utf8[pos] == '\r' || utf8[pos] == '\n')) ++pos;

        const std::string_view line = rustyfiles_detail::trimViewA(noComment);
        if (line.empty()) continue;

        // 续接多行数组
        if (!pendingArrayKey.empty()) {
            pendingArrayAccum.push_back(' ');
            pendingArrayAccum.append(line.data(), line.size());
            bracketDepth += countBracketDelta(line);
            if (bracketDepth <= 0) {
                processKeyValue(pendingArrayKey, pendingArrayAccum);
                pendingArrayKey.clear();
                pendingArrayAccum.clear();
                bracketDepth = 0;
            }
            continue;
        }

        // [[array_of_tables]]
        if (line.size() >= 4 && line[0] == '[' && line[1] == '[' &&
            line[line.size() - 2] == ']' && line[line.size() - 1] == ']') {
            flushTabTable();
            const std::string header = rustyfiles_detail::toLowerA(
                rustyfiles_detail::trimViewA(line.substr(2, line.size() - 4)));
            currentRole = classifyTableHeaderRole(header, /*isArrayTable=*/true);
            continue;
        }

        // [table]
        if (line.size() >= 2 && line.front() == '[' && line.back() == ']') {
            flushTabTable();
            const std::string header = rustyfiles_detail::toLowerA(
                rustyfiles_detail::trimViewA(line.substr(1, line.size() - 2)));
            currentRole = classifyTableHeaderRole(header, /*isArrayTable=*/false);
            continue;
        }

        const size_t eqPos = line.find('=');
        if (eqPos == std::string_view::npos || eqPos == 0) continue;
        const std::string_view keyPart = rustyfiles_detail::trimViewA(line.substr(0, eqPos));
        const std::string_view valPart = rustyfiles_detail::trimViewA(line.substr(eqPos + 1));

        const int delta = countBracketDelta(valPart);
        if (delta > 0) {
            pendingArrayKey.assign(keyPart.data(), keyPart.size());
            pendingArrayAccum.assign(valPart.data(), valPart.size());
            bracketDepth = delta;
            continue;
        }
        processKeyValue(keyPart, valPart);
    }

    flushTabTable();
    if (!pendingArrayKey.empty()) {
        processKeyValue(pendingArrayKey, pendingArrayAccum);
    }
    return state;
}

/// 多状态融合 + 标题文件夹名消歧纯函数（按开放协作 -> 标题消歧 -> 显式字段 -> 活动索引 -> last_path -> 首个有效候选裁决）
inline RustyFilesFolderSnapshot selectBestRustyFilesSnapshot(
    const std::vector<RustyFilesParsedState>& orderedStates,
    std::wstring_view windowTitle,
    bool verifyExists = true) {
    RustyFilesFolderSnapshot snap{};

    auto isAcceptable = [verifyExists](const std::wstring& dir) -> bool {
        if (dir.empty()) return false;
        return !verifyExists || isRustyFilesDirectoryExistingW(dir);
    };

    const auto titleHints = extractFolderNameHintsFromTitleW(windowTitle);

    // 汇总全部真实存在的候选目录（保持文件与语义优先级顺序并去重）
    for (const auto& st : orderedStates) {
        if (isAcceptable(st.explicitActivePathW)) {
            rustyfiles_detail::appendUniquePathW(snap.allOpenFoldersW, st.explicitActivePathW);
        }
        for (const auto& p : st.tabPathsW) {
            if (isAcceptable(p)) {
                rustyfiles_detail::appendUniquePathW(snap.allOpenFoldersW, p);
            }
        }
        if (isAcceptable(st.lastVisitedPathW)) {
            rustyfiles_detail::appendUniquePathW(snap.allOpenFoldersW, st.lastVisitedPathW);
        }
        for (const auto& p : st.allCandidatePathsW) {
            if (isAcceptable(p)) {
                rustyfiles_detail::appendUniquePathW(snap.allOpenFoldersW, p);
            }
        }
        for (const auto& p : st.historyAndBookmarkPathsW) {
            if (isAcceptable(p)) {
                rustyfiles_detail::appendUniquePathW(snap.allOpenFoldersW, p);
            }
        }
    }

    // 1. 开放协作协议文件（如 active_folder.txt / active_path.txt）最高优先
    for (const auto& st : orderedStates) {
        if (st.isExplicitOpenProtocolFile && isAcceptable(st.explicitActivePathW)) {
            snap.activeFolderW = st.explicitActivePathW;
            snap.valid = true;
            break;
        }
    }

    // 2. 若未由开放协议文件直接锁定，按各状态文件优先级依次裁决（结合多标签标题文件夹名消歧）
    if (!snap.valid) {
        for (const auto& st : orderedStates) {
            // 2a. 若窗口标题有文件夹名提示，优先找与任意提示段精确匹配的候选路径
            for (const auto& titleHint : titleHints) {
                if (isAcceptable(st.explicitActivePathW) &&
                    doesFolderPathMatchTitleHintW(st.explicitActivePathW, titleHint)) {
                    snap.activeFolderW = st.explicitActivePathW;
                    snap.valid = true;
                    break;
                }
                for (const auto& tabPath : st.tabPathsW) {
                    if (isAcceptable(tabPath) && doesFolderPathMatchTitleHintW(tabPath, titleHint)) {
                        snap.activeFolderW = tabPath;
                        snap.valid = true;
                        break;
                    }
                }
                if (snap.valid) break;
                if (isAcceptable(st.lastVisitedPathW) &&
                    doesFolderPathMatchTitleHintW(st.lastVisitedPathW, titleHint)) {
                    snap.activeFolderW = st.lastVisitedPathW;
                    snap.valid = true;
                    break;
                }
                for (const auto& histPath : st.historyAndBookmarkPathsW) {
                    if (isAcceptable(histPath) && doesFolderPathMatchTitleHintW(histPath, titleHint)) {
                        snap.activeFolderW = histPath;
                        snap.valid = true;
                        break;
                    }
                }
                if (snap.valid) break;
                for (const auto& candPath : st.allCandidatePathsW) {
                    if (isAcceptable(candPath) && doesFolderPathMatchTitleHintW(candPath, titleHint)) {
                        snap.activeFolderW = candPath;
                        snap.valid = true;
                        break;
                    }
                }
                if (snap.valid) break;
            }
            if (snap.valid) break;

            // 2b. 无标题匹配时：显式活动字段 -> active_tab 索引 -> last_path -> 首个有效 tab -> 常规候选 -> 历史/书签
            if (isAcceptable(st.explicitActivePathW)) {
                snap.activeFolderW = st.explicitActivePathW;
                snap.valid = true;
                break;
            }
            if (st.activeTabIndex >= 0 &&
                static_cast<size_t>(st.activeTabIndex) < st.tabPathsW.size() &&
                isAcceptable(st.tabPathsW[static_cast<size_t>(st.activeTabIndex)])) {
                snap.activeFolderW = st.tabPathsW[static_cast<size_t>(st.activeTabIndex)];
                snap.valid = true;
                break;
            }
            if (isAcceptable(st.lastVisitedPathW)) {
                snap.activeFolderW = st.lastVisitedPathW;
                snap.valid = true;
                break;
            }
            for (const auto& tabPath : st.tabPathsW) {
                if (isAcceptable(tabPath)) {
                    snap.activeFolderW = tabPath;
                    snap.valid = true;
                    break;
                }
            }
            if (snap.valid) break;
            for (const auto& candPath : st.allCandidatePathsW) {
                if (isAcceptable(candPath)) {
                    snap.activeFolderW = candPath;
                    snap.valid = true;
                    break;
                }
            }
            if (snap.valid) break;
            for (const auto& histPath : st.historyAndBookmarkPathsW) {
                if (isAcceptable(histPath)) {
                    snap.activeFolderW = histPath;
                    snap.valid = true;
                    break;
                }
            }
            if (snap.valid) break;
        }
    }

    // 3. 确保 activeFolderW 置于 allOpenFoldersW 首位
    if (snap.valid && !snap.activeFolderW.empty()) {
        std::vector<std::wstring> ordered;
        ordered.reserve(snap.allOpenFoldersW.size() + 1);
        ordered.push_back(snap.activeFolderW);
        for (const auto& p : snap.allOpenFoldersW) {
            rustyfiles_detail::appendUniquePathW(ordered, p);
        }
        snap.allOpenFoldersW = std::move(ordered);
    }
    return snap;
}

/// 从给定配置/数据目录列表扫描并增量缓存读取 RustyFiles 会话状态（支持离线单元测试注入目录）
inline RustyFilesFolderSnapshot queryRustyFilesSessionFromDirs(
    const std::vector<std::wstring>& candidateDirs,
    std::wstring_view windowTitle,
    bool verifyExists = true) {
    struct ScannedFileInfo {
        std::wstring fullPathW;
        std::wstring extLowerW;
        int tier = 2;          // 0 = 开放协作文件, 1 = 会话/状态文件, 2 = 配置文件/其他
        int dirPriority = 0;   // 目录越靠前优先级越高
        uint64_t mtime100ns = 0;
        uint64_t fileSize = 0;
    };

    auto classifyFileTier = [](std::wstring_view fileNameLower) -> int {
        static constexpr std::wstring_view kTier0[] = {
            L"active_folder.txt", L"active_path.txt", L"current_folder.txt", L"current_dir.txt",
            L"active_folder.json", L"active_path.json", L"current_dir.json",
            L"active_folder.toml", L"active_path.toml", L"current_dir.toml"
        };
        for (const auto& name : kTier0) {
            if (fileNameLower == name) return 0;
        }
        static constexpr std::wstring_view kTier1[] = {
            L"session.json", L"last_session.json", L"state.json", L"tabs.json",
            L"workspace.json", L"workspaces.json", L"window_state.json",
            L"session.toml", L"sessions.toml", L"last_session.toml", L"state.toml",
            L"tabs.toml", L"workspace.toml", L"window_state.toml",
            L"recent.json", L"history.json", L"recent_paths.json",
            L"recent.toml", L"history.toml", L"recent_paths.toml"
        };
        for (const auto& name : kTier1) {
            if (fileNameLower == name) return 1;
        }
        return 2;
    };

    auto shouldSkipFileName = [](std::wstring_view fileNameLower) -> bool {
        if (fileNameLower.find(L"crash") != std::wstring_view::npos) return true;
        if (fileNameLower.find(L"debug") != std::wstring_view::npos && fileNameLower.ends_with(L".txt")) return true;
        if (fileNameLower.ends_with(L".log.txt")) return true;
        return false;
    };

    std::vector<ScannedFileInfo> scanned;
    scanned.reserve(16);
    std::unordered_set<std::wstring> seenFilesLower;

    auto scanSingleDirectory = [&](const std::wstring& dirPath, int dirPriority) {
        if (dirPath.empty() || scanned.size() >= kRustyFilesMaxScannedFiles) return;
        std::wstring pattern = dirPath;
        if (!pattern.empty() && pattern.back() != L'\\' && pattern.back() != L'/') {
            pattern.push_back(L'\\');
        }
        pattern.push_back(L'*');

        WIN32_FIND_DATAW fd{};
        HANDLE hFind = FindFirstFileW(pattern.c_str(), &fd);
        if (hFind == INVALID_HANDLE_VALUE) return;

        do {
            if (scanned.size() >= kRustyFilesMaxScannedFiles) break;
            if ((fd.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0) continue;
            const uint64_t fsize = (static_cast<uint64_t>(fd.nFileSizeHigh) << 32) | fd.nFileSizeLow;
            if (fsize == 0 || fsize > kRustyFilesMaxSessionFileBytes) continue;

            const std::wstring nameLower = rustyfiles_detail::toLowerW(fd.cFileName);
            const size_t dot = nameLower.rfind(L'.');
            if (dot == std::wstring::npos) continue;
            const std::wstring extLower = nameLower.substr(dot);
            if (extLower != L".json" && extLower != L".toml" && extLower != L".txt") continue;
            if (shouldSkipFileName(nameLower)) continue;

            std::wstring fullPath = dirPath;
            if (!fullPath.empty() && fullPath.back() != L'\\' && fullPath.back() != L'/') {
                fullPath.push_back(L'\\');
            }
            fullPath.append(fd.cFileName);
            const std::wstring fullLower = rustyfiles_detail::toLowerW(fullPath);
            if (!seenFilesLower.insert(fullLower).second) continue;

            const uint64_t mtime = (static_cast<uint64_t>(fd.ftLastWriteTime.dwHighDateTime) << 32) |
                                   fd.ftLastWriteTime.dwLowDateTime;
            scanned.push_back(ScannedFileInfo{
                std::move(fullPath),
                extLower,
                classifyFileTier(nameLower),
                dirPriority,
                mtime,
                fsize
            });
        } while (FindNextFileW(hFind, &fd));

        FindClose(hFind);
    };

    for (size_t i = 0; i < candidateDirs.size(); ++i) {
        const std::wstring normDir = normalizeRustyFilesDirectoryW(candidateDirs[i]);
        if (normDir.empty() || !isRustyFilesDirectoryExistingW(normDir)) continue;
        scanSingleDirectory(normDir, static_cast<int>(i));

        // 仅检查常见 1 层子目录（state / sessions / data），避免深度遍历
        static constexpr const wchar_t* kSubDirs[] = {L"state", L"sessions", L"data"};
        for (const wchar_t* sub : kSubDirs) {
            if (scanned.size() >= kRustyFilesMaxScannedFiles) break;
            std::wstring subPath = normDir;
            if (subPath.back() != L'\\') subPath.push_back(L'\\');
            subPath.append(sub);
            if (isRustyFilesDirectoryExistingW(subPath)) {
                scanSingleDirectory(subPath, static_cast<int>(i));
            }
        }
    }

    if (scanned.empty()) return {};

    // 按 tier 升序 -> 修改时间降序 -> 目录优先级升序 排序
    std::sort(scanned.begin(), scanned.end(), [](const ScannedFileInfo& a, const ScannedFileInfo& b) {
        if (a.tier != b.tier) return a.tier < b.tier;
        if (a.mtime100ns != b.mtime100ns) return a.mtime100ns > b.mtime100ns;
        return a.dirPriority < b.dirPriority;
    });

    std::vector<RustyFilesParsedState> orderedStates;
    orderedStates.reserve(scanned.size());

    auto& store = rustyfiles_detail::stateCacheStore();
    for (const auto& info : scanned) {
        const std::wstring cacheKey = rustyfiles_detail::toLowerW(info.fullPathW);
        bool cacheHit = false;
        RustyFilesParsedState parsed{};

        {
            std::lock_guard lock(store.mutex);
            auto it = store.entries.find(cacheKey);
            if (it != store.entries.end() &&
                it->second.mtime100ns == info.mtime100ns &&
                it->second.fileSize == info.fileSize) {
                parsed = it->second.parsed;
                ++store.hitCount;
                cacheHit = true;
            }
        }

        if (!cacheHit) {
            std::string rawBytes;
            rustyfiles_detail::readBoundedFileBytesToString(info.fullPathW, rawBytes);
            if (!rawBytes.empty()) {
                const bool isOpenProto = (info.tier == 0);
                if (info.extLowerW == L".json") {
                    parsed = parseRustyFilesJsonState(rawBytes, isOpenProto);
                } else if (info.extLowerW == L".toml") {
                    parsed = parseRustyFilesTomlState(rawBytes, isOpenProto);
                } else {
                    parsed = parseRustyFilesPlainTextState(rawBytes, isOpenProto);
                }
            }
            std::lock_guard lock(store.mutex);
            if (store.entries.size() >= kRustyFilesMaxStateCacheEntries) {
                store.entries.clear();
            }
            store.entries[cacheKey] = rustyfiles_detail::CachedStateFileEntry{
                info.mtime100ns,
                info.fileSize,
                parsed
            };
        }

        if (!parsed.explicitActivePathW.empty() || !parsed.lastVisitedPathW.empty() ||
            !parsed.tabPathsW.empty() || !parsed.historyAndBookmarkPathsW.empty() ||
            !parsed.allCandidatePathsW.empty()) {
            orderedStates.push_back(std::move(parsed));
        }
    }

    return selectBestRustyFilesSnapshot(orderedStates, windowTitle, verifyExists);
}

/// 收集指定 RustyFiles 窗口对应的候选配置/状态目录（按 RUSTYFILES_CONFIG_DIR -> %APPDATA% -> %LOCALAPPDATA% 排序）
inline std::vector<std::wstring> collectRustyFilesConfigDirsForWindow(HWND topHwnd = nullptr) {
    std::vector<std::wstring> dirs;
    dirs.reserve(6);

    auto pushDir = [&](const std::wstring& raw) {
        const std::wstring norm = normalizeRustyFilesDirectoryW(raw);
        if (!norm.empty()) {
            rustyfiles_detail::appendUniquePathW(dirs, norm);
        }
    };

    // 1. 目标进程环境变量 RUSTYFILES_CONFIG_DIR 与命令行 --config-dir
    if (topHwnd && IsWindow(topHwnd)) {
        DWORD pid = 0;
        GetWindowThreadProcessId(topHwnd, &pid);
        if (pid != 0) {
            const auto hints = rustyfiles_detail::queryRemoteProcessHintsSafe(pid);
            if (!hints.configDirW.empty()) {
                pushDir(hints.configDirW);
            }
            const std::wstring cmdLine = WinUtils::queryProcessCommandLine(pid);
            if (!cmdLine.empty()) {
                const std::wstring cliCfg = rustyfiles_detail::extractConfigDirFromCommandLineW(cmdLine);
                if (!cliCfg.empty()) {
                    pushDir(cliCfg);
                }
            }
        }
    }

    // 2. 当前进程与当前用户注册表环境变量 RUSTYFILES_CONFIG_DIR
    pushDir(rustyfiles_detail::readEnvVarW(L"RUSTYFILES_CONFIG_DIR"));
    pushDir(rustyfiles_detail::readUserRegistryEnvVarW(L"RUSTYFILES_CONFIG_DIR"));

    // 3. 标准用户目录 %APPDATA%\rustyfiles 与 %LOCALAPPDATA%\rustyfiles
    const std::wstring roaming = rustyfiles_detail::getKnownFolderPathW(FOLDERID_RoamingAppData, L"APPDATA");
    if (!roaming.empty()) {
        pushDir(roaming + L"\\rustyfiles");
    }
    const std::wstring local = rustyfiles_detail::getKnownFolderPathW(FOLDERID_LocalAppData, L"LOCALAPPDATA");
    if (!local.empty()) {
        pushDir(local + L"\\rustyfiles");
    }
    return dirs;
}

/// 通道 2 窗口级便捷入口：从真实环境与 AppData 目录读取会话快照
inline RustyFilesFolderSnapshot queryRustyFilesSessionForWindow(
    HWND topHwnd,
    std::wstring_view windowTitle = L"") {
    std::wstring titleOwned;
    if (windowTitle.empty() && topHwnd && IsWindow(topHwnd)) {
        titleOwned = rustyfiles_detail::readWindowTextBoundedW(topHwnd);
        windowTitle = titleOwned;
    }
    const auto dirs = collectRustyFilesConfigDirsForWindow(topHwnd);
    if (dirs.empty()) return {};
    return queryRustyFilesSessionFromDirs(dirs, windowTitle, /*verifyExists=*/true);
}

// ── 通道 3：面包屑片段组装纯函数 & 有界 UIA 探测 ─────────────────────────────

inline bool isDriveRootOnlyW(std::wstring_view normalizedDir) noexcept {
    return normalizedDir.size() == 3 && std::iswalpha(normalizedDir[0]) &&
           normalizedDir[1] == L':' && normalizedDir[2] == L'\\';
}

/// 纯函数：从连续可见面包屑文本片段（如 ["Local Disk (C:)", "repo", "Tools3000"]）组装并验证真实存在目录
inline std::wstring assemblePathFromBreadcrumbTokens(
    const std::vector<std::wstring>& tokens,
    const std::function<bool(std::wstring_view)>& existsFn,
    std::wstring_view titleFolderHint = L"") {
    if (tokens.empty() || !existsFn) return {};

    // 1. 若任意单个片段本身就是非根完整目录路径（如 "C:\repo\Tools3000"），直接优先返回；
    //    纯盘符根（如 "C:\"）留给第 2 步作为面包屑起点，避免截断后续子目录片段。
    for (const auto& rawTok : tokens) {
        const std::wstring full = extractFullDirectoryPathFromTitleW(rawTok, /*verifyExists=*/false);
        if (!full.empty() && !isDriveRootOnlyW(full) && existsFn(full)) {
            return full;
        }
    }

    // 2. 从每个识别到的盘符根或 UNC 根起，向后贪婪组装连续存在的目录片段
    struct AssembledCandidate {
        std::wstring pathW;
        int depth = 0;
        bool matchesHint = false;
    };
    AssembledCandidate best{};

    auto considerCandidate = [&](const std::wstring& pathW, int depth) {
        if (pathW.empty()) return;
        const bool hintMatch = !titleFolderHint.empty() && doesFolderPathMatchTitleHintW(pathW, titleFolderHint);
        const bool better = best.pathW.empty() ||
            (hintMatch && !best.matchesHint && depth >= 1) ||
            (hintMatch == best.matchesHint && depth > best.depth);
        if (better) {
            best = AssembledCandidate{pathW, depth, hintMatch};
        }
    };

    for (size_t i = 0; i < tokens.size(); ++i) {
        std::wstring root = rustyfiles_detail::extractDriveRootFromTokenW(tokens[i]);
        size_t nextIdx = i + 1;

        // 兼容分段 UNC 根：["\\server", "share", "dir"]
        if (root.empty()) {
            const std::wstring t0 = rustyfiles_detail::trimW(rustyfiles_detail::stripBidiChars(tokens[i]));
            if (t0.size() >= 3 && t0[0] == L'\\' && t0[1] == L'\\' && t0.find(L'\\', 2) == std::wstring::npos &&
                i + 1 < tokens.size()) {
                size_t j = i + 1;
                while (j < tokens.size() && rustyfiles_detail::isSeparatorOnlyBreadcrumbToken(tokens[j])) ++j;
                if (j < tokens.size()) {
                    const std::wstring share = rustyfiles_detail::trimW(rustyfiles_detail::stripBidiChars(tokens[j]));
                    if (rustyfiles_detail::isSafePathSegmentName(share)) {
                        root = t0 + L"\\" + share;
                        nextIdx = j + 1;
                    }
                }
            }
        }
        if (root.empty()) continue;

        const std::wstring normRoot = normalizeRustyFilesDirectoryW(root);
        if (normRoot.empty() || !existsFn(normRoot)) continue;

        std::wstring current = normRoot;
        int depth = 0;
        for (size_t j = nextIdx; j < tokens.size(); ++j) {
            const std::wstring tok = rustyfiles_detail::trimW(rustyfiles_detail::stripBidiChars(tokens[j]));
            if (rustyfiles_detail::isSeparatorOnlyBreadcrumbToken(tok)) {
                continue;
            }
            if (!rustyfiles_detail::isSafePathSegmentName(tok)) {
                break;
            }
            std::wstring nextPath = current;
            if (nextPath.back() != L'\\') nextPath.push_back(L'\\');
            nextPath.append(tok);
            if (existsFn(nextPath)) {
                current = std::move(nextPath);
                ++depth;
            } else {
                break;
            }
        }
        considerCandidate(current, depth);
    }

    return best.pathW;
}

/// 便捷重载：绑定真实文件系统目录存在性检查
inline std::wstring assemblePathFromBreadcrumbTokens(
    const std::vector<std::wstring>& tokens,
    std::wstring_view titleFolderHint = L"") {
    return assemblePathFromBreadcrumbTokens(
        tokens,
        [](std::wstring_view p) { return isRustyFilesDirectoryExistingW(p); },
        titleFolderHint);
}

// 通道 3 有界 UIA 探测实现已下沉至 ActiveFolderDetector.cpp（由 ActiveFolderDetector.h 导出）

// ── 通道 4 & 通道 5 (L3)：开放窗口 GlobalAtom 属性、进程 CWD 与受控进程目录句柄兜底 ──

/// 纯函数守卫：过滤目标进程自身安装目录与 Windows 系统目录，避免将默认启动 CWD 误报为浏览目录
inline bool shouldAcceptProcessCwdFallbackW(
    std::wstring_view rawCwd,
    std::wstring_view rawExeDir,
    std::wstring_view rawWindowsDir) {
    const std::wstring cwd = normalizeRustyFilesDirectoryW(rawCwd);
    if (cwd.empty()) return false;

    const std::wstring exeDir = normalizeRustyFilesDirectoryW(rawExeDir);
    if (!exeDir.empty() && rustyfiles_detail::equalsIgnoreCaseW(cwd, exeDir)) {
        return false;
    }

    const std::wstring winDir = normalizeRustyFilesDirectoryW(rawWindowsDir);
    if (!winDir.empty()) {
        if (rustyfiles_detail::equalsIgnoreCaseW(cwd, winDir)) return false;
        const std::wstring sys32 = winDir + L"\\System32";
        const std::wstring sysWow = winDir + L"\\SysWOW64";
        if (rustyfiles_detail::equalsIgnoreCaseW(cwd, sys32) ||
            rustyfiles_detail::equalsIgnoreCaseW(cwd, sysWow)) {
            return false;
        }
    }
    return true;
}

// L3 进程目录句柄噪声过滤、候选择优与 NtQuerySystemInformation 兜底实现下沉至 ActiveFolderDetector.cpp（由 ActiveFolderDetector.h 导出）

/// 读取顶层窗口通过标准 Win32 GlobalAtom 窗口属性暴露的活动目录（开放上游无缝扩展协议）
inline std::wstring queryRustyFilesWindowPropertyPathW(HWND topHwnd, bool verifyExists = true) {
    if (!topHwnd || !IsWindow(topHwnd)) return {};
    static constexpr const wchar_t* kPropNames[] = {
        L"RustyFiles.ActiveFolderAtom",
        L"Tools3000.ActiveFolderAtom",
        L"ActiveFolderAtom"
    };
    for (const wchar_t* propName : kPropNames) {
        HANDLE rawVal = GetPropW(topHwnd, propName);
        const uintptr_t atomNum = reinterpret_cast<uintptr_t>(rawVal);
        if (atomNum < kWin32MinStringAtom || atomNum > kWin32MaxStringAtom) {
            continue;
        }
        wchar_t atomBuf[512]{};
        const UINT len = GlobalGetAtomNameW(
            static_cast<ATOM>(atomNum), atomBuf, static_cast<int>(std::size(atomBuf)));
        if (len == 0) continue;
        const std::wstring norm = normalizeRustyFilesDirectoryW(std::wstring_view(atomBuf, len));
        if (!norm.empty() && (!verifyExists || isRustyFilesDirectoryExistingW(norm))) {
            return norm;
        }
    }
    return {};
}

/// 通道 4 & 5 综合兜底：开放窗口 GlobalAtom 属性 -> 目标进程非默认 CWD -> L3 受控进程目录句柄探测
inline std::wstring queryRustyFilesFallbackFolderForWindow(
    HWND topHwnd,
    std::wstring_view windowTitle = L"") {
    if (!topHwnd || !IsWindow(topHwnd)) return {};

    const std::wstring propDir = queryRustyFilesWindowPropertyPathW(topHwnd, /*verifyExists=*/true);
    if (!propDir.empty()) {
        return propDir;
    }

    DWORD pid = 0;
    GetWindowThreadProcessId(topHwnd, &pid);
    if (pid == 0) return {};

    const auto hints = rustyfiles_detail::queryRemoteProcessHintsSafe(pid);
    if (!hints.cwdW.empty()) {
        const std::wstring cwd = normalizeRustyFilesDirectoryW(hints.cwdW);
        if (!cwd.empty() && isRustyFilesDirectoryExistingW(cwd)) {
            std::wstring exeDir;
            const std::wstring exePath = WinUtils::getProcessPathFromWindow(topHwnd);
            if (!exePath.empty()) {
                const size_t sep = exePath.find_last_of(L"\\/");
                if (sep != std::wstring::npos) {
                    exeDir = exePath.substr(0, sep);
                }
            }

            wchar_t winDirBuf[MAX_PATH]{};
            const UINT winLen = GetWindowsDirectoryW(winDirBuf, static_cast<UINT>(std::size(winDirBuf)));
            const std::wstring winDir = (winLen > 0 && winLen < std::size(winDirBuf))
                ? std::wstring(winDirBuf, winLen)
                : std::wstring{};

            if (shouldAcceptProcessCwdFallbackW(cwd, exeDir, winDir)) {
                return cwd;
            }
        }
    }

    // L3 最终只读兜底：有界进程目录句柄探测（仅检查 FILE_TYPE_DISK 且带噪声过滤）
    const std::wstring fromHandle = queryProcessDirectoryHandleFallbackW(topHwnd, windowTitle);
    if (!fromHandle.empty() && isRustyFilesDirectoryExistingW(fromHandle)) {
        return fromHandle;
    }
    return {};
}

// ── 单元测试辅助接口（隔离状态文件解析缓存） ──────────────────────────────────

inline void clearRustyFilesStateCacheForTest() {
    auto& store = rustyfiles_detail::stateCacheStore();
    std::lock_guard lock(store.mutex);
    store.entries.clear();
    store.hitCount = 0;
}

inline uint64_t getRustyFilesStateCacheHitCountForTest() {
    auto& store = rustyfiles_detail::stateCacheStore();
    std::lock_guard lock(store.mutex);
    return store.hitCount;
}

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_UTILS_RUSTYFILESFOLDERHELPER_H
