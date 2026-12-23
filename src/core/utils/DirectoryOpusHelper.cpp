#include "core/utils/DirectoryOpusHelper.h"

#include "core/logger/Logger.h"
#include "core/utils/WinUtils.h"

#include <algorithm>
#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstring>
#include <cwctype>
#include <filesystem>
#include <fstream>
#include <limits>
#include <mutex>
#include <thread>
#include <unordered_set>
#include <vector>

namespace tools3000::core {

namespace {

constexpr uint32_t kMinDopusQueryTimeoutMs = 40;
constexpr uint32_t kMaxDopusQueryTimeoutMs = 1200;
constexpr uint32_t kDopusBgRefreshTimeoutMs = 500;
constexpr uint64_t kDopusCacheFreshTtlMs = 400;
constexpr uint64_t kDopusCacheWarmTtlMs = 2500;
constexpr uint64_t kDopusCacheBgRefreshThresholdMs = 900;
constexpr uint64_t kDopusPrewarmMinIntervalMs = 180;
constexpr uint64_t kDopusFailedAttemptCooldownMs = 150;
constexpr size_t kMaxDopusXmlBytes = 512 * 1024;

bool equalsAsciiIgnoreCase(std::wstring_view a, std::wstring_view b) noexcept {
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); ++i) {
        if (std::towlower(a[i]) != std::towlower(b[i])) return false;
    }
    return true;
}

std::wstring toLowerW(std::wstring_view s) {
    std::wstring out;
    out.reserve(s.size());
    for (wchar_t ch : s) {
        out.push_back(static_cast<wchar_t>(std::towlower(ch)));
    }
    return out;
}

std::wstring trimW(std::wstring_view s) {
    size_t start = 0;
    while (start < s.size() && std::iswspace(s[start])) ++start;
    size_t end = s.size();
    while (end > start && std::iswspace(s[end - 1])) --end;
    return std::wstring(s.substr(start, end - start));
}

bool isBidiControlCharW(wchar_t ch) noexcept {
    return ch == 0x200E || ch == 0x200F ||
           (ch >= 0x202A && ch <= 0x202E) ||
           (ch >= 0x2066 && ch <= 0x2069);
}

std::wstring stripBidiCharsW(std::wstring_view raw) {
    std::wstring out;
    out.reserve(raw.size());
    for (wchar_t ch : raw) {
        if (!isBidiControlCharW(ch)) {
            out.push_back(ch);
        }
    }
    return out;
}

size_t findAsciiIgnoreCase(std::wstring_view haystack, std::wstring_view needle, size_t startPos) noexcept {
    if (needle.empty() || startPos >= haystack.size() || needle.size() > haystack.size() - startPos) {
        return std::wstring_view::npos;
    }
    const size_t limit = haystack.size() - needle.size();
    for (size_t i = startPos; i <= limit; ++i) {
        bool match = true;
        for (size_t j = 0; j < needle.size(); ++j) {
            if (std::towlower(haystack[i + j]) != std::towlower(needle[j])) {
                match = false;
                break;
            }
        }
        if (match) return i;
    }
    return std::wstring_view::npos;
}

std::wstring decodeXmlBytesToWide(std::string_view rawBytes) {
    if (rawBytes.empty()) return {};
    // UTF-16LE BOM (FF FE)
    if (rawBytes.size() >= 2 &&
        static_cast<unsigned char>(rawBytes[0]) == 0xFF &&
        static_cast<unsigned char>(rawBytes[1]) == 0xFE) {
        const size_t wcharCount = (rawBytes.size() - 2) / 2;
        std::wstring out(wcharCount, L'\0');
        std::memcpy(out.data(), rawBytes.data() + 2, wcharCount * sizeof(wchar_t));
        return out;
    }
    // UTF-16BE BOM (FE FF)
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
    // UTF-8 BOM (EF BB BF)
    bool hadUtf8Bom = false;
    if (rawBytes.size() >= 3 &&
        static_cast<unsigned char>(rawBytes[0]) == 0xEF &&
        static_cast<unsigned char>(rawBytes[1]) == 0xBB &&
        static_cast<unsigned char>(rawBytes[2]) == 0xBF) {
        rawBytes.remove_prefix(3);
        hadUtf8Bom = true;
    }
    if (rawBytes.empty()) return {};
    UINT codePage = CP_UTF8;
    DWORD flags = hadUtf8Bom ? 0u : static_cast<DWORD>(MB_ERR_INVALID_CHARS);
    int needed = MultiByteToWideChar(
        codePage, flags, rawBytes.data(), static_cast<int>(rawBytes.size()), nullptr, 0);
    if (needed <= 0 && !hadUtf8Bom) {
        // 兼容非 UTF-8 本地代码页输出（避免中文路径直接解空）
        codePage = CP_ACP;
        flags = 0;
        needed = MultiByteToWideChar(
            codePage, flags, rawBytes.data(), static_cast<int>(rawBytes.size()), nullptr, 0);
    }
    if (needed <= 0) return {};
    std::wstring out(static_cast<size_t>(needed), L'\0');
    MultiByteToWideChar(
        codePage, flags, rawBytes.data(), static_cast<int>(rawBytes.size()), out.data(), needed);
    return out;
}

std::wstring unescapeXmlEntities(std::wstring_view input) {
    std::wstring out;
    out.reserve(input.size());
    for (size_t i = 0; i < input.size(); ++i) {
        if (input[i] != L'&') {
            out.push_back(input[i]);
            continue;
        }
        const size_t semi = input.find(L';', i + 1);
        if (semi == std::wstring_view::npos || semi - i > 12) {
            out.push_back(input[i]);
            continue;
        }
        const std::wstring_view ent = input.substr(i + 1, semi - i - 1);
        if (ent == L"amp") {
            out.push_back(L'&');
        } else if (ent == L"lt") {
            out.push_back(L'<');
        } else if (ent == L"gt") {
            out.push_back(L'>');
        } else if (ent == L"quot") {
            out.push_back(L'"');
        } else if (ent == L"apos") {
            out.push_back(L'\'');
        } else if (ent.size() >= 2 && ent[0] == L'#') {
            uint32_t cp = 0;
            bool ok = true;
            if (ent[1] == L'x' || ent[1] == L'X') {
                if (ent.size() <= 2) ok = false;
                for (size_t j = 2; ok && j < ent.size(); ++j) {
                    const wchar_t c = ent[j];
                    cp <<= 4;
                    if (c >= L'0' && c <= L'9') cp |= static_cast<uint32_t>(c - L'0');
                    else if (c >= L'a' && c <= L'f') cp |= static_cast<uint32_t>(10 + c - L'a');
                    else if (c >= L'A' && c <= L'F') cp |= static_cast<uint32_t>(10 + c - L'A');
                    else ok = false;
                }
            } else {
                for (size_t j = 1; ok && j < ent.size(); ++j) {
                    const wchar_t c = ent[j];
                    if (c >= L'0' && c <= L'9') cp = cp * 10u + static_cast<uint32_t>(c - L'0');
                    else ok = false;
                }
            }
            if (ok && cp > 0 && cp <= 0x10FFFFu) {
                if (cp <= 0xFFFFu) {
                    out.push_back(static_cast<wchar_t>(cp));
                } else {
                    const uint32_t adj = cp - 0x10000u;
                    out.push_back(static_cast<wchar_t>(0xD800u + (adj >> 10)));
                    out.push_back(static_cast<wchar_t>(0xDC00u + (adj & 0x3FFu)));
                }
            } else {
                out.append(input.substr(i, semi - i + 1));
            }
        } else {
            out.append(input.substr(i, semi - i + 1));
        }
        i = semi;
    }
    return out;
}

std::wstring extractXmlAttribute(std::wstring_view tagAttrs, std::wstring_view attrName) {
    size_t pos = 0;
    while (pos < tagAttrs.size()) {
        while (pos < tagAttrs.size() && (std::iswspace(tagAttrs[pos]) || tagAttrs[pos] == L'/')) ++pos;
        if (pos >= tagAttrs.size()) break;
        const size_t nameStart = pos;
        while (pos < tagAttrs.size() && !std::iswspace(tagAttrs[pos]) &&
               tagAttrs[pos] != L'=' && tagAttrs[pos] != L'/') {
            ++pos;
        }
        const std::wstring_view name = tagAttrs.substr(nameStart, pos - nameStart);
        while (pos < tagAttrs.size() && std::iswspace(tagAttrs[pos])) ++pos;
        if (pos >= tagAttrs.size() || tagAttrs[pos] != L'=') continue;
        ++pos;
        while (pos < tagAttrs.size() && std::iswspace(tagAttrs[pos])) ++pos;
        if (pos >= tagAttrs.size()) break;
        std::wstring_view val;
        if (tagAttrs[pos] == L'"' || tagAttrs[pos] == L'\'') {
            const wchar_t quote = tagAttrs[pos++];
            const size_t valStart = pos;
            const size_t valEnd = tagAttrs.find(quote, pos);
            if (valEnd == std::wstring_view::npos) break;
            val = tagAttrs.substr(valStart, valEnd - valStart);
            pos = valEnd + 1;
        } else {
            const size_t valStart = pos;
            while (pos < tagAttrs.size() && !std::iswspace(tagAttrs[pos]) && tagAttrs[pos] != L'/') ++pos;
            val = tagAttrs.substr(valStart, pos - valStart);
        }
        if (equalsAsciiIgnoreCase(name, attrName)) {
            return unescapeXmlEntities(val);
        }
    }
    return {};
}

bool isAttrTruthy(std::wstring_view val) noexcept {
    const std::wstring trimmed = trimW(val);
    return trimmed == L"1" ||
           equalsAsciiIgnoreCase(trimmed, L"true") ||
           equalsAsciiIgnoreCase(trimmed, L"yes");
}

/// Directory Opus 13 `/info paths` 的 active_tab 属性在左/上栏为 "1"、右/下栏为 "2"，非活动标签为 "0" 或省略
bool isActiveTabAttrTruthy(std::wstring_view val) noexcept {
    const std::wstring trimmed = trimW(val);
    if (trimmed.empty()) return false;
    if (equalsAsciiIgnoreCase(trimmed, L"true") || equalsAsciiIgnoreCase(trimmed, L"yes")) {
        return true;
    }
    if (trimmed == L"0" || equalsAsciiIgnoreCase(trimmed, L"false") || equalsAsciiIgnoreCase(trimmed, L"no")) {
        return false;
    }
    bool allDigits = true;
    bool hasNonZero = false;
    for (wchar_t ch : trimmed) {
        if (ch < L'0' || ch > L'9') {
            allDigits = false;
            break;
        }
        if (ch != L'0') hasNonZero = true;
    }
    return allDigits && hasNonZero;
}

size_t findTagEndRespectingQuotes(std::wstring_view xml, size_t startPos) noexcept {
    wchar_t activeQuote = L'\0';
    for (size_t i = startPos; i < xml.size(); ++i) {
        const wchar_t ch = xml[i];
        if (activeQuote != L'\0') {
            if (ch == activeQuote) {
                activeQuote = L'\0';
            }
            continue;
        }
        if (ch == L'"' || ch == L'\'') {
            activeQuote = ch;
        } else if (ch == L'>') {
            return i;
        }
    }
    return std::wstring_view::npos;
}

bool isVirtualOpusUriW(std::wstring_view rawPath) noexcept {
    const std::wstring cleaned = trimW(stripBidiCharsW(rawPath));
    return cleaned.find(L"://") != std::wstring::npos ||
           cleaned.rfind(L"::{", 0) == 0 ||
           cleaned.rfind(L"/{", 0) == 0;
}

bool tryParseUnsigned(std::wstring_view digits, uint32_t base, uint64_t& out) noexcept {
    if (digits.empty() || (base != 10u && base != 16u)) return false;
    uint64_t acc = 0;
    constexpr uint64_t kMaxU64 = (std::numeric_limits<uint64_t>::max)();
    for (wchar_t ch : digits) {
        uint32_t d = 0;
        if (ch >= L'0' && ch <= L'9') {
            d = static_cast<uint32_t>(ch - L'0');
        } else if (base == 16u && ch >= L'a' && ch <= L'f') {
            d = 10u + static_cast<uint32_t>(ch - L'a');
        } else if (base == 16u && ch >= L'A' && ch <= L'F') {
            d = 10u + static_cast<uint32_t>(ch - L'A');
        } else {
            return false;
        }
        if (acc > (kMaxU64 - d) / base) return false;
        acc = acc * base + d;
    }
    out = acc;
    return true;
}

bool hwndValuesEqual(uint64_t a, uint64_t b) noexcept {
    if (a == 0 || b == 0) return false;
    if (a == b) return true;
    // Windows 64-bit USER handles use 32-bit significant bits (sign-extended in some interop paths)
    return static_cast<uint32_t>(a) != 0 && static_cast<uint32_t>(a) == static_cast<uint32_t>(b);
}

bool matchesTargetHwndAttribute(std::wstring_view raw, uint64_t targetVal) noexcept {
    if (targetVal == 0) return false;
    const std::wstring trimmed = trimW(raw);
    if (trimmed.empty()) return false;

    if (trimmed.size() > 2 && trimmed[0] == L'0' && (trimmed[1] == L'x' || trimmed[1] == L'X')) {
        uint64_t hexVal = 0;
        return tryParseUnsigned(std::wstring_view(trimmed).substr(2), 16u, hexVal) &&
               hwndValuesEqual(hexVal, targetVal);
    }

    bool hasHexAlpha = false;
    for (wchar_t ch : trimmed) {
        if ((ch >= L'a' && ch <= L'f') || (ch >= L'A' && ch <= L'F')) {
            hasHexAlpha = true;
            break;
        }
    }
    if (hasHexAlpha) {
        uint64_t hexVal = 0;
        return tryParseUnsigned(trimmed, 16u, hexVal) && hwndValuesEqual(hexVal, targetVal);
    }

    // 纯数字无前缀：绝不走 C 风格 base=0 八进制陷阱！同时兼容零填充/无前缀 hex 与十进制 HWND
    uint64_t hexVal = 0;
    uint64_t decVal = 0;
    const bool hexOk = tryParseUnsigned(trimmed, 16u, hexVal);
    const bool decOk = tryParseUnsigned(trimmed, 10u, decVal);
    if (trimmed.size() > 1 && trimmed[0] == L'0') {
        if (hexOk && hwndValuesEqual(hexVal, targetVal)) return true;
        return decOk && hwndValuesEqual(decVal, targetVal);
    }
    if (decOk && hwndValuesEqual(decVal, targetVal)) return true;
    return hexOk && hwndValuesEqual(hexVal, targetVal);
}

std::wstring normalizeRealFilesystemPathW(std::wstring_view rawPath) {
    std::wstring path = trimW(stripBidiCharsW(rawPath));
    if (path.size() >= 2 && path.front() == L'"' && path.back() == L'"') {
        path = trimW(std::wstring_view(path).substr(1, path.size() - 2));
    }
    if (path.size() < 2) return {};

    // 剥离 \\?\UNC\ 与 \\?\ 长路径前缀
    if (path.size() > 8 && equalsAsciiIgnoreCase(std::wstring_view(path).substr(0, 8), L"\\\\?\\UNC\\")) {
        path = L"\\\\" + path.substr(8);
    } else if (path.size() > 4 && path.compare(0, 4, L"\\\\?\\") == 0) {
        path.erase(0, 4);
    }

    // 过滤 Directory Opus 虚拟命名空间（coll://, ftp://, lib://, mtp://, desktop://, ::{CLSID} 等）
    if (path.find(L"://") != std::wstring::npos ||
        path.rfind(L"::{", 0) == 0 ||
        path.rfind(L"/{", 0) == 0) {
        return {};
    }

    const bool isDrive = std::iswalpha(path[0]) && path[1] == L':' &&
                         (path.size() == 2 || path[2] == L'\\' || path[2] == L'/');
    const bool isUnc = (path.size() >= 5 &&
                        ((path[0] == L'\\' && path[1] == L'\\') ||
                         (path[0] == L'/' && path[1] == L'/')));
    if (!isDrive && !isUnc) return {};

    std::replace(path.begin(), path.end(), L'/', L'\\');
    if (isDrive) {
        path[0] = static_cast<wchar_t>(std::towupper(path[0]));
        if (path.size() == 2) {
            path.push_back(L'\\');
        } else {
            while (path.size() > 3 && path.back() == L'\\') {
                path.pop_back();
            }
        }
    } else {
        while (path.size() > 2 && path.back() == L'\\') {
            path.pop_back();
        }
        // UNC 至少包含 \\host\share
        const size_t shareSlash = path.find(L'\\', 2);
        if (shareSlash == std::wstring::npos || shareSlash + 1 >= path.size()) {
            return {};
        }
    }
    return path;
}

HWND resolveRootWindowFast(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return nullptr;
    HWND root = GetAncestor(hwnd, GA_ROOT);
    return (root && IsWindow(root)) ? root : hwnd;
}

std::wstring readTopWindowTitleFast(HWND rootHwnd) noexcept {
    if (!rootHwnd || !IsWindow(rootHwnd)) return {};
    try {
        wchar_t buf[512]{};
        // 对跨进程顶层窗口，GetWindowTextW 直接读内核窗口标题，零跨进程消息阻塞
        const int len = GetWindowTextW(rootHwnd, buf, static_cast<int>(std::size(buf)));
        if (len <= 0) return {};
        return std::wstring(buf, static_cast<size_t>(len));
    } catch (...) {
        return {};
    }
}

struct ScopedWinHandle {
    HANDLE h = nullptr;
    ScopedWinHandle() noexcept = default;
    explicit ScopedWinHandle(HANDLE handle) noexcept : h(handle) {}
    ~ScopedWinHandle() { reset(); }
    ScopedWinHandle(const ScopedWinHandle&) = delete;
    ScopedWinHandle& operator=(const ScopedWinHandle&) = delete;
    void reset(HANDLE next = nullptr) noexcept {
        if (h && h != INVALID_HANDLE_VALUE) {
            CloseHandle(h);
        }
        h = next;
    }
    HANDLE get() const noexcept { return h; }
    bool valid() const noexcept { return h != nullptr && h != INVALID_HANDLE_VALUE; }
};

struct DopusRtLocation {
    std::filesystem::path path;
    const char* source = "none";
};

bool isRegularFileFast(const std::filesystem::path& p) noexcept {
    if (p.empty()) return false;
    const DWORD attrs = GetFileAttributesW(p.c_str());
    return attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY) == 0;
}

std::filesystem::path resolveDopusRtFromCandidatePath(std::wstring_view rawVal) {
    std::wstring cleaned = trimW(rawVal);
    if (cleaned.empty()) return {};
    if (cleaned.front() == L'"') {
        const size_t closeQ = cleaned.find(L'"', 1);
        if (closeQ != std::wstring::npos && closeQ > 1) {
            cleaned = cleaned.substr(1, closeQ - 1);
        } else {
            cleaned.erase(0, 1);
        }
    } else {
        // 剥离 DisplayIcon 常见尾部 ",0" 索引
        const size_t comma = cleaned.find(L',');
        if (comma != std::wstring::npos) {
            cleaned.resize(comma);
        }
    }
    cleaned = trimW(cleaned);
    if (cleaned.empty()) return {};

    const std::filesystem::path cand(cleaned);
    const DWORD attrs = GetFileAttributesW(cand.c_str());
    if (attrs == INVALID_FILE_ATTRIBUTES) return {};

    if ((attrs & FILE_ATTRIBUTE_DIRECTORY) != 0) {
        const std::filesystem::path rt = cand / L"dopusrt.exe";
        return isRegularFileFast(rt) ? rt : std::filesystem::path{};
    }
    if (equalsAsciiIgnoreCase(cand.filename().wstring(), L"dopusrt.exe")) {
        return cand;
    }
    const std::filesystem::path siblingRt = cand.parent_path() / L"dopusrt.exe";
    return isRegularFileFast(siblingRt) ? siblingRt : std::filesystem::path{};
}

std::wstring readRegistryStringValueW(HKEY root, const wchar_t* subKey, const wchar_t* valueName, REGSAM extraFlags) {
    HKEY hKey = nullptr;
    if (RegOpenKeyExW(root, subKey, 0, KEY_READ | extraFlags, &hKey) != ERROR_SUCCESS || !hKey) {
        return {};
    }
    DWORD type = 0;
    DWORD byteLen = 0;
    std::wstring result;
    if (RegQueryValueExW(hKey, valueName, nullptr, &type, nullptr, &byteLen) == ERROR_SUCCESS &&
        (type == REG_SZ || type == REG_EXPAND_SZ) &&
        byteLen >= sizeof(wchar_t) && byteLen <= 4096) {
        std::wstring buf(byteLen / sizeof(wchar_t) + 1, L'\0');
        DWORD readLen = byteLen;
        if (RegQueryValueExW(hKey, valueName, nullptr, &type,
                             reinterpret_cast<LPBYTE>(buf.data()), &readLen) == ERROR_SUCCESS) {
            buf.resize(wcslen(buf.c_str()));
            if (type == REG_EXPAND_SZ && !buf.empty()) {
                wchar_t expanded[1024]{};
                const DWORD expLen = ExpandEnvironmentStringsW(buf.c_str(), expanded, static_cast<DWORD>(std::size(expanded)));
                if (expLen > 0 && expLen < std::size(expanded)) {
                    buf.assign(expanded, expLen - 1);
                }
            }
            result = std::move(buf);
        }
    }
    RegCloseKey(hKey);
    return result;
}

std::wstring readEnvVarW(const wchar_t* name) {
    wchar_t buf[1024]{};
    const DWORD len = GetEnvironmentVariableW(name, buf, static_cast<DWORD>(std::size(buf)));
    if (len == 0 || len >= std::size(buf)) return {};
    return std::wstring(buf, len);
}

std::filesystem::path locateDopusRtFromRegistry() noexcept {
    try {
        struct RegProbe {
            HKEY root;
            const wchar_t* subKey;
            const wchar_t* valueName;
        };
        static const RegProbe kProbes[] = {
            {HKEY_LOCAL_MACHINE, L"SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\dopusrt.exe", nullptr},
            {HKEY_LOCAL_MACHINE, L"SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\dopus.exe", nullptr},
            {HKEY_LOCAL_MACHINE, L"SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\dopus.exe", L"Path"},
            {HKEY_CURRENT_USER,  L"SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\dopus.exe", nullptr},
            {HKEY_LOCAL_MACHINE, L"SOFTWARE\\GPSoftware\\Directory Opus", L"InstallDir"},
            {HKEY_LOCAL_MACHINE, L"SOFTWARE\\GPSoftware\\Directory Opus", L"Path"},
            {HKEY_LOCAL_MACHINE, L"SOFTWARE\\GPSoftware\\Directory Opus", nullptr},
            {HKEY_CURRENT_USER,  L"SOFTWARE\\GPSoftware\\Directory Opus", L"InstallDir"},
            {HKEY_LOCAL_MACHINE, L"SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Directory Opus", L"InstallLocation"},
            {HKEY_LOCAL_MACHINE, L"SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Directory Opus", L"DisplayIcon"},
        };
        static constexpr REGSAM kViews[] = {KEY_WOW64_64KEY, 0};
        for (const auto& probe : kProbes) {
            for (REGSAM view : kViews) {
                const std::wstring val = readRegistryStringValueW(probe.root, probe.subKey, probe.valueName, view);
                if (val.empty()) continue;
                const std::filesystem::path hit = resolveDopusRtFromCandidatePath(val);
                if (!hit.empty()) return hit;
            }
        }
    } catch (...) {
    }
    return {};
}

std::filesystem::path locateDopusRtFromDefaultDirs() noexcept {
    try {
        const std::wstring progFiles = readEnvVarW(L"ProgramFiles");
        const std::wstring progFiles86 = readEnvVarW(L"ProgramFiles(x86)");
        const std::wstring localAppData = readEnvVarW(L"LOCALAPPDATA");
        std::vector<std::filesystem::path> candidates;
        if (!progFiles.empty()) candidates.push_back(std::filesystem::path(progFiles) / L"GPSoftware" / L"Directory Opus" / L"dopusrt.exe");
        if (!progFiles86.empty()) candidates.push_back(std::filesystem::path(progFiles86) / L"GPSoftware" / L"Directory Opus" / L"dopusrt.exe");
        if (!localAppData.empty()) candidates.push_back(std::filesystem::path(localAppData) / L"GPSoftware" / L"Directory Opus" / L"dopusrt.exe");
        candidates.emplace_back(L"C:\\Program Files\\GPSoftware\\Directory Opus\\dopusrt.exe");
        for (const auto& cand : candidates) {
            if (isRegularFileFast(cand)) {
                return cand;
            }
        }
    } catch (...) {
    }
    return {};
}

std::mutex g_dopusRtCacheMutex;
std::filesystem::path g_cachedFallbackDopusRtPath;

DopusRtLocation locateDopusRtBesideWindow(HWND dopusHwnd) noexcept {
    try {
        // Tier 1（最权威 0 猜路径）：由活体窗口所属进程镜像直接定位同目录 dopusrt.exe
        DWORD pid = 0;
        if (dopusHwnd && IsWindow(dopusHwnd)) {
            GetWindowThreadProcessId(dopusHwnd, &pid);
        }
        std::wstring exePathW;
        if (pid != 0) {
            ScopedWinHandle hProc(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid));
            if (hProc.valid()) {
                wchar_t exeBuf[1024]{};
                DWORD exeLen = static_cast<DWORD>(std::size(exeBuf));
                if (QueryFullProcessImageNameW(hProc.get(), 0, exeBuf, &exeLen) && exeLen > 0) {
                    exePathW.assign(exeBuf, exeLen);
                }
            }
            if (exePathW.empty()) {
                // 回退至 WinUtils 免句柄 NtQuerySystemInformation(SystemProcessIdInformation) 查询
                exePathW = WinUtils::getProcessPathFromWindow(dopusHwnd);
            }
        }
        if (!exePathW.empty()) {
            const std::filesystem::path exePath(exePathW);
            const std::filesystem::path rtPath = exePath.parent_path() / L"dopusrt.exe";
            if (isRegularFileFast(rtPath)) {
                return DopusRtLocation{rtPath, "process_dir"};
            }
        }

        // 先尝试进程级缓存的回退路径（免反复扫注册表）
        {
            std::lock_guard lock(g_dopusRtCacheMutex);
            if (!g_cachedFallbackDopusRtPath.empty() && isRegularFileFast(g_cachedFallbackDopusRtPath)) {
                return DopusRtLocation{g_cachedFallbackDopusRtPath, "cached_fallback"};
            }
        }

        // Tier 2：官方注册表 App Paths / GPSoftware / Uninstall
        if (const std::filesystem::path regRt = locateDopusRtFromRegistry(); !regRt.empty()) {
            std::lock_guard lock(g_dopusRtCacheMutex);
            g_cachedFallbackDopusRtPath = regRt;
            return DopusRtLocation{regRt, "registry"};
        }

        // Tier 3：标准默认安装目录兜底
        if (const std::filesystem::path defRt = locateDopusRtFromDefaultDirs(); !defRt.empty()) {
            std::lock_guard lock(g_dopusRtCacheMutex);
            g_cachedFallbackDopusRtPath = defRt;
            return DopusRtLocation{defRt, "default_dir"};
        }
    } catch (...) {
    }
    return {};
}

struct ScopedTempXmlFile {
    std::filesystem::path path;
    ~ScopedTempXmlFile() {
        if (!path.empty()) {
            std::error_code ec;
            std::filesystem::remove(path, ec);
        }
    }
};

struct UserEnvFns {
    using CreateEnvBlockFn = BOOL(WINAPI*)(LPVOID*, HANDLE, BOOL);
    using DestroyEnvBlockFn = BOOL(WINAPI*)(LPVOID);
    CreateEnvBlockFn createBlock = nullptr;
    DestroyEnvBlockFn destroyBlock = nullptr;
};

const UserEnvFns& getUserEnvFns() noexcept {
    static const UserEnvFns fns = []() {
        UserEnvFns out{};
        if (HMODULE mod = LoadLibraryW(L"userenv.dll")) {
            out.createBlock = reinterpret_cast<UserEnvFns::CreateEnvBlockFn>(
                GetProcAddress(mod, "CreateEnvironmentBlock"));
            out.destroyBlock = reinterpret_cast<UserEnvFns::DestroyEnvBlockFn>(
                GetProcAddress(mod, "DestroyEnvironmentBlock"));
        }
        return out;
    }();
    return fns;
}

std::wstring extractEnvDirFromBlock(const void* envBlock, const wchar_t* varName) {
    if (!envBlock || !varName) return {};
    const auto* ptr = static_cast<const wchar_t*>(envBlock);
    const std::wstring_view target(varName);
    while (*ptr != L'\0') {
        const size_t len = wcslen(ptr);
        const std::wstring_view entry(ptr, len);
        const size_t eq = entry.find(L'=');
        if (eq != std::wstring_view::npos && eq == target.size() &&
            equalsAsciiIgnoreCase(entry.substr(0, eq), target)) {
            return trimW(entry.substr(eq + 1));
        }
        ptr += len + 1;
    }
    return {};
}

HANDLE duplicatePrimaryTokenFromPid(DWORD pid) noexcept {
    if (pid == 0) return nullptr;
    ScopedWinHandle hProc(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid));
    if (!hProc.valid()) return nullptr;
    ScopedWinHandle rawToken;
    {
        HANDLE raw = nullptr;
        if (!OpenProcessToken(hProc.get(), TOKEN_DUPLICATE | TOKEN_QUERY, &raw) || !raw) {
            return nullptr;
        }
        rawToken.reset(raw);
    }
    HANDLE primaryToken = nullptr;
    if (!DuplicateTokenEx(
            rawToken.get(),
            TOKEN_ASSIGN_PRIMARY | TOKEN_DUPLICATE | TOKEN_QUERY |
                TOKEN_ADJUST_DEFAULT | TOKEN_ADJUST_SESSIONID,
            nullptr,
            SecurityImpersonation,
            TokenPrimary,
            &primaryToken)) {
        return nullptr;
    }
    return primaryToken;
}

/// 当 Tools3000 提权 (High IL) 而目标 dopus.exe 运行在标准用户 (Medium IL) 时，
/// 复制目标 dopus.exe（或回退桌面 explorer.exe）主令牌，以相同完整性级别运行 dopusrt.exe，彻底规避 UIPI 阻断 IPC。
HANDLE acquireMatchingUnelevatedPrimaryToken(HWND dopusRootHwnd, const char*& outTokenSource) noexcept {
    outTokenSource = "none";
    DWORD dopusPid = 0;
    if (dopusRootHwnd && IsWindow(dopusRootHwnd)) {
        GetWindowThreadProcessId(dopusRootHwnd, &dopusPid);
    }
    if (dopusPid != 0 && dopusPid != GetCurrentProcessId()) {
        if (HANDLE tok = duplicatePrimaryTokenFromPid(dopusPid)) {
            outTokenSource = "dopus_process_token";
            return tok;
        }
    }
    if (HWND shellWnd = GetShellWindow()) {
        DWORD shellPid = 0;
        GetWindowThreadProcessId(shellWnd, &shellPid);
        if (shellPid != 0) {
            if (HANDLE tok = duplicatePrimaryTokenFromPid(shellPid)) {
                outTokenSource = "shell_explorer_token";
                return tok;
            }
        }
    }
    return nullptr;
}

std::filesystem::path preferSafeShortTempDir(const std::filesystem::path& rawDir) {
    const std::wstring dirStr = rawDir.wstring();
    bool needsShortening = false;
    for (wchar_t ch : dirStr) {
        if (std::iswspace(ch) || ch == L',' || ch == L'"' || static_cast<uint32_t>(ch) > 0x7Fu) {
            needsShortening = true;
            break;
        }
    }
    if (!needsShortening) {
        return rawDir;
    }
    wchar_t shortBuf[MAX_PATH + 32]{};
    const DWORD shortLen = GetShortPathNameW(dirStr.c_str(), shortBuf, static_cast<DWORD>(std::size(shortBuf)));
    if (shortLen > 0 && shortLen < std::size(shortBuf)) {
        const std::wstring candidate(shortBuf, shortLen);
        bool clean = true;
        for (wchar_t ch : candidate) {
            if (std::iswspace(ch) || ch == L',' || ch == L'"') {
                clean = false;
                break;
            }
        }
        if (clean) {
            const DWORD attrs = GetFileAttributesW(candidate.c_str());
            if (attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0) {
                return std::filesystem::path(candidate);
            }
        }
    }
    return rawDir;
}

enum class DopusRtInfoCommand : uint8_t {
    Paths = 0,
    ListSel = 1,
};

std::atomic<uint64_t> g_dopusTempSeq{0};

std::string runDopusRtExportXml(
    HWND dopusRootHwnd,
    uint32_t timeoutMs,
    HANDLE stopEvent,
    DopusRtInfoCommand infoCommand = DopusRtInfoCommand::Paths) noexcept {
    try {
        const auto startClock = std::chrono::steady_clock::now();
        const DopusRtLocation rtLoc = locateDopusRtBesideWindow(dopusRootHwnd);
        if (rtLoc.path.empty()) {
            LOG_DEBUG_L("Directory Opus 未找到 dopusrt.exe（进程目录/注册表/默认目录均未命中），回退控件与 UIA 探测",
                        "Directory Opus dopusrt.exe not found (process_dir/registry/default_dir all missed); falling back to control and UIA probe");
            return {};
        }

        const bool selfElevated = WinUtils::isCurrentProcessElevated();
        const auto targetAccess = WinUtils::queryWindowProcessAccess(dopusRootHwnd);
        const bool targetHigherThanSelf = !selfElevated && targetAccess.tokenQueryOk && targetAccess.tokenElevated;
        if (targetHigherThanSelf) {
            LOG_DEBUG_L("Directory Opus 进程处于高权限而当前 Tools3000 为标准权限，跨权限 dopusrt /info 可能受 UIPI 限制",
                        "Directory Opus process is elevated while Tools3000 is standard user; cross-elevation dopusrt /info may be restricted by UIPI");
        }

        // 关键根治 (#408)：Tools3000 提权 (High IL) 而 dopus.exe 运行于标准用户 (Medium IL) 时，
        // 必须以与 dopus.exe 对齐的非提权主令牌启动 dopusrt.exe，避免 Windows UIPI 拦截双向 IPC 导致超时或空文件。
        const bool wantDeElevatedLaunch = selfElevated && (!targetAccess.tokenQueryOk || !targetAccess.tokenElevated);
        ScopedWinHandle primaryToken;
        const char* tokenSource = "none";
        LPVOID envBlock = nullptr;
        struct ScopedEnvBlock {
            LPVOID* ptr;
            ~ScopedEnvBlock() {
                if (ptr && *ptr) {
                    const auto& fns = getUserEnvFns();
                    if (fns.destroyBlock) {
                        fns.destroyBlock(*ptr);
                    }
                    *ptr = nullptr;
                }
            }
        } envGuard{&envBlock};

        if (wantDeElevatedLaunch) {
            primaryToken.reset(acquireMatchingUnelevatedPrimaryToken(dopusRootHwnd, tokenSource));
            if (primaryToken.valid()) {
                const auto& fns = getUserEnvFns();
                if (fns.createBlock) {
                    (void)fns.createBlock(&envBlock, primaryToken.get(), FALSE);
                }
            }
        }

        // 优先选用目标令牌对应的 TEMP 目录（解决双账号 UAC 下标准用户 dopus.exe 无法写入管理员 %TEMP% 的问题）
        std::filesystem::path tempBaseDir;
        if (envBlock) {
            std::wstring targetTemp = extractEnvDirFromBlock(envBlock, L"TEMP");
            if (targetTemp.empty()) {
                targetTemp = extractEnvDirFromBlock(envBlock, L"TMP");
            }
            if (!targetTemp.empty()) {
                const DWORD attrs = GetFileAttributesW(targetTemp.c_str());
                if (attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0) {
                    tempBaseDir = std::filesystem::path(targetTemp);
                }
            }
        }
        if (tempBaseDir.empty()) {
            wchar_t tempDirBuf[MAX_PATH + 1]{};
            const DWORD tempLen = GetTempPathW(static_cast<DWORD>(std::size(tempDirBuf)), tempDirBuf);
            if (tempLen == 0 || tempLen >= std::size(tempDirBuf)) return {};
            tempBaseDir = std::filesystem::path(tempDirBuf);
        }
        tempBaseDir = preferSafeShortTempDir(tempBaseDir);

        ScopedTempXmlFile tempXml{};
        const uint64_t seq = g_dopusTempSeq.fetch_add(1, std::memory_order_relaxed) + 1;
        const wchar_t* filePrefix = (infoCommand == DopusRtInfoCommand::ListSel)
            ? L"t3k_dopus_sel_"
            : L"t3k_dopus_";
        tempXml.path = tempBaseDir /
                       (std::wstring(filePrefix) + std::to_wstring(GetCurrentProcessId()) +
                        L"_" + std::to_wstring(seq) + L".xml");

        const std::wstring cmdLineTemplate = (infoCommand == DopusRtInfoCommand::ListSel)
            ? (L"\"" + rtLoc.path.wstring() + L"\" " + buildDirectoryOpusListSelArgs(tempXml.path.wstring()))
            : buildDopusRtInfoPathsCommandLine(rtLoc.path.wstring(), tempXml.path.wstring());

        STARTUPINFOW si{};
        si.cb = sizeof(si);
        si.dwFlags = STARTF_USESHOWWINDOW;
        si.wShowWindow = SW_HIDE;
        PROCESS_INFORMATION pi{};

        const wchar_t* workDir = rtLoc.path.parent_path().c_str();
        BOOL created = FALSE;
        const char* launchMode = "direct";
        DWORD lastErr = 0;

        if (primaryToken.valid()) {
            const DWORD flags = CREATE_NO_WINDOW | (envBlock ? CREATE_UNICODE_ENVIRONMENT : 0u);
            std::wstring cmdCopy = cmdLineTemplate;
            created = CreateProcessWithTokenW(
                primaryToken.get(),
                0,
                rtLoc.path.c_str(),
                cmdCopy.data(),
                flags,
                envBlock,
                workDir,
                &si,
                &pi);
            if (created) {
                launchMode = "deelevated_token";
            } else {
                lastErr = GetLastError();
                std::wstring cmdRetry = cmdLineTemplate;
                created = CreateProcessWithTokenW(
                    primaryToken.get(),
                    LOGON_WITH_PROFILE,
                    rtLoc.path.c_str(),
                    cmdRetry.data(),
                    flags,
                    envBlock,
                    workDir,
                    &si,
                    &pi);
                if (created) {
                    launchMode = "deelevated_token_profile";
                } else {
                    lastErr = GetLastError();
                }
            }
        }

        if (!created) {
            // 使用常规优先级（避免 BELOW_NORMAL_PRIORITY_CLASS 在杀软扫描与系统负载下饥饿超时）
            std::wstring cmdDirect = cmdLineTemplate;
            created = CreateProcessW(
                rtLoc.path.c_str(),
                cmdDirect.data(),
                nullptr,
                nullptr,
                FALSE,
                CREATE_NO_WINDOW,
                nullptr,
                workDir,
                &si,
                &pi);
            if (!created) {
                lastErr = GetLastError();
                LOG_DEBUG_L("Directory Opus dopusrt 启动失败: source={}, mode={}, token={}, err={}",
                            "Directory Opus dopusrt launch failed: source={}, mode={}, token={}, err={}",
                            rtLoc.source, launchMode, tokenSource, lastErr);
                return {};
            }
            launchMode = primaryToken.valid() ? "direct_after_token_fallback" : "direct";
        }

        const uint32_t boundedMs = std::clamp(timeoutMs, kMinDopusQueryTimeoutMs, kMaxDopusQueryTimeoutMs);
        DWORD waitRes = WAIT_FAILED;
        if (stopEvent) {
            HANDLE handles[2] = {pi.hProcess, stopEvent};
            waitRes = WaitForMultipleObjects(2, handles, FALSE, boundedMs);
        } else {
            waitRes = WaitForSingleObject(pi.hProcess, boundedMs);
        }

        if (waitRes == WAIT_TIMEOUT || waitRes == WAIT_OBJECT_0 + 1) {
            TerminateProcess(pi.hProcess, 1);
            CloseHandle(pi.hThread);
            CloseHandle(pi.hProcess);
            if (waitRes == WAIT_TIMEOUT) {
                LOG_DEBUG_L("Directory Opus 路径导出超时（{}ms, source={}, mode={}, token={}），已安全回退至控件/UIA 探测",
                            "Directory Opus dopusrt /info timed out ({}ms, source={}, mode={}, token={}); falling back to control/UIA probe",
                            boundedMs, rtLoc.source, launchMode, tokenSource);
            }
            return {};
        }
        DWORD exitCode = 0;
        (void)GetExitCodeProcess(pi.hProcess, &exitCode);
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
        if (waitRes != WAIT_OBJECT_0) return {};

        std::ifstream ifs(tempXml.path, std::ios::binary);
        const auto elapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
            std::chrono::steady_clock::now() - startClock).count();
        if (!ifs.is_open()) {
            LOG_DEBUG_L("Directory Opus dopusrt 退出但未生成 XML 文件: exit={}, elapsed={}ms, source={}, mode={}",
                        "Directory Opus dopusrt exited without XML file: exit={}, elapsed={}ms, source={}, mode={}",
                        exitCode, elapsedMs, rtLoc.source, launchMode);
            return {};
        }

        std::string rawBytes;
        rawBytes.resize(kMaxDopusXmlBytes);
        ifs.read(rawBytes.data(), static_cast<std::streamsize>(kMaxDopusXmlBytes));
        rawBytes.resize(static_cast<size_t>(ifs.gcount()));
        ifs.close();
        LOG_DEBUG_L("Directory Opus dopusrt 导出完成: bytes={}, elapsed={}ms, exit={}, source={}, mode={}",
                    "Directory Opus dopusrt export finished: bytes={}, elapsed={}ms, exit={}, source={}, mode={}",
                    rawBytes.size(), elapsedMs, exitCode, rtLoc.source, launchMode);
        return rawBytes;
    } catch (...) {
        return {};
    }
}

class DopusQueryCoordinator {
public:
    static DopusQueryCoordinator& instance() {
        static DopusQueryCoordinator coord;
        return coord;
    }

    DirectoryOpusSnapshot tryGetCached(HWND rootHwnd, uint64_t maxAgeMs) noexcept {
        try {
            if (!rootHwnd || !IsWindow(rootHwnd)) return {};
            const std::wstring titleNow = readTopWindowTitleFast(rootHwnd);
            const uint64_t nowMs = GetTickCount64();
            std::string xmlCopy;
            bool scheduleBgRefresh = false;
            {
                std::lock_guard lock(m_mutex);
                if (!m_cacheValid || m_rawXmlBytes.empty() || nowMs < m_cachedAtMs) {
                    return {};
                }
                const uint64_t ageMs = nowMs - m_cachedAtMs;
                if (ageMs > maxAgeMs) {
                    return {};
                }
                // 标题变更即判定同窗已切目录/切标签，立即失效缓存防止返回过时目录
                if (m_cachedForHwnd == rootHwnd && m_cachedTitleSnapshot != titleNow) {
                    return {};
                }
                // 跨窗口复用仅在极短新鲜窗口内生效（dopusrt 一次导出含全部 Lister）
                if (m_cachedForHwnd != rootHwnd && ageMs > kDopusCacheFreshTtlMs) {
                    return {};
                }
                xmlCopy = m_rawXmlBytes;
                if (ageMs >= kDopusCacheBgRefreshThresholdMs && !m_inFlight && !m_shuttingDown) {
                    scheduleBgRefresh = true;
                }
            }
            if (scheduleBgRefresh) {
                prewarmAsync(rootHwnd, kDopusBgRefreshTimeoutMs);
            }
            return parseDirectoryOpusPathsXml(xmlCopy, rootHwnd);
        } catch (...) {
            return {};
        }
    }

    DirectoryOpusSnapshot query(HWND rootHwnd, uint32_t timeoutMs) noexcept {
        try {
            if (!rootHwnd || !IsWindow(rootHwnd)) return {};
            const uint32_t boundedBudgetMs = std::clamp(timeoutMs, kMinDopusQueryTimeoutMs, kMaxDopusQueryTimeoutMs);
            const auto startClock = std::chrono::steady_clock::now();
            const auto deadline = startClock + std::chrono::milliseconds(boundedBudgetMs);
            const std::wstring titleNow = readTopWindowTitleFast(rootHwnd);

            std::string xmlFromCache;
            bool needExecuteNow = false;
            bool scheduleBgRefresh = false;
            {
                std::unique_lock lock(m_mutex);
                if (m_shuttingDown) return {};

                const uint64_t nowMs = GetTickCount64();
                if (canServeCachedLocked(rootHwnd, titleNow, nowMs, kDopusCacheWarmTtlMs, scheduleBgRefresh)) {
                    xmlFromCache = m_rawXmlBytes;
                } else if (m_inFlight) {
                    // Singleflight 合并：直接搭便车等待在途预热/查询，避免并发拉起第二个 dopusrt.exe
                    const uint64_t startGen = m_generation;
                    (void)m_doneCv.wait_until(lock, deadline, [this, startGen]() {
                        return m_shuttingDown || !m_inFlight || m_generation != startGen;
                    });
                    if (m_shuttingDown) return {};
                    const uint64_t afterWaitMs = GetTickCount64();
                    if (canServeCachedLocked(rootHwnd, titleNow, afterWaitMs, kDopusCacheWarmTtlMs, scheduleBgRefresh)) {
                        xmlFromCache = m_rawXmlBytes;
                    } else if (!m_inFlight &&
                               !(m_lastFailedHwnd == rootHwnd &&
                                 afterWaitMs >= m_lastFailedAtMs &&
                                 (afterWaitMs - m_lastFailedAtMs) < kDopusFailedAttemptCooldownMs)) {
                        const auto nowSteady = std::chrono::steady_clock::now();
                        if (nowSteady < deadline) {
                            const auto rem = std::chrono::duration_cast<std::chrono::milliseconds>(deadline - nowSteady).count();
                            if (rem >= static_cast<int64_t>(kMinDopusQueryTimeoutMs)) {
                                m_inFlight = true;
                                needExecuteNow = true;
                            }
                        }
                    }
                } else {
                    m_inFlight = true;
                    needExecuteNow = true;
                }
            }

            if (scheduleBgRefresh) {
                prewarmAsync(rootHwnd, kDopusBgRefreshTimeoutMs);
            }
            if (!xmlFromCache.empty()) {
                return parseDirectoryOpusPathsXml(xmlFromCache, rootHwnd);
            }
            if (!needExecuteNow) {
                return {};
            }

            const auto nowSteady = std::chrono::steady_clock::now();
            const int64_t remMs = (nowSteady < deadline)
                ? std::chrono::duration_cast<std::chrono::milliseconds>(deadline - nowSteady).count()
                : 0;
            const uint32_t execBudgetMs = static_cast<uint32_t>(
                std::clamp<int64_t>(remMs, kMinDopusQueryTimeoutMs, boundedBudgetMs));

            const std::string freshXml = executeAndStore(rootHwnd, titleNow, execBudgetMs);
            if (freshXml.empty()) return {};
            const auto parsed = parseDirectoryOpusPathsXml(freshXml, rootHwnd);
            LOG_DEBUG_L("Directory Opus XML 解析结果: valid={}, hasActive={}, totalOpen={}, virtualOnly={}",
                        "Directory Opus XML parse result: valid={}, hasActive={}, totalOpen={}, virtualOnly={}",
                        parsed.valid, !parsed.activeFolderW.empty(), parsed.allOpenFoldersW.size(),
                        parsed.targetListerMatchedVirtualOnly);
            return parsed;
        } catch (...) {
            return {};
        }
    }

    void prewarmAsync(HWND rootHwnd, uint32_t timeoutMs) noexcept {
        try {
            if (!rootHwnd || !IsWindow(rootHwnd)) return;
            const std::wstring titleNow = readTopWindowTitleFast(rootHwnd);
            const uint64_t nowMs = GetTickCount64();
            std::lock_guard lock(m_mutex);
            if (m_shuttingDown) return;
            if (m_inFlight) return;
            if (m_cacheValid && m_cachedForHwnd == rootHwnd &&
                m_cachedTitleSnapshot == titleNow &&
                nowMs >= m_cachedAtMs &&
                (nowMs - m_cachedAtMs) < kDopusPrewarmMinIntervalMs) {
                return;
            }
            ensureWorkerStartedLocked();
            if (!m_workerRunning) return;
            m_pendingPrewarmHwnd = rootHwnd;
            m_pendingPrewarmTimeoutMs = std::clamp(timeoutMs, 120u, kMaxDopusQueryTimeoutMs);
            m_hasPendingPrewarm = true;
            m_wakeCv.notify_one();
        } catch (...) {
        }
    }

    void seedCacheForTest(std::string_view rawXmlBytes, HWND targetHwnd,
                          std::wstring_view titleSnapshot, uint64_t ageOffsetMs) noexcept {
        try {
            std::lock_guard lock(m_mutex);
            const uint64_t nowMs = GetTickCount64();
            m_cachedAtMs = (nowMs >= ageOffsetMs) ? (nowMs - ageOffsetMs) : 0;
            m_cachedForHwnd = targetHwnd;
            m_cachedTitleSnapshot.assign(titleSnapshot);
            m_rawXmlBytes.assign(rawXmlBytes);
            m_cacheValid = !m_rawXmlBytes.empty();
            ++m_generation;
        } catch (...) {
        }
    }

    void clearCacheForTest() noexcept {
        try {
            std::lock_guard lock(m_mutex);
            m_cacheValid = false;
            m_cachedAtMs = 0;
            m_cachedForHwnd = nullptr;
            m_cachedTitleSnapshot.clear();
            m_rawXmlBytes.clear();
            m_lastFailedHwnd = nullptr;
            m_lastFailedAtMs = 0;
        } catch (...) {
        }
    }

    HANDLE stopEventHandle() const noexcept { return m_stopEvent; }

    void shutdown() noexcept {
        std::thread toJoin;
        {
            std::lock_guard lock(m_mutex);
            m_shuttingDown = true;
            m_workerRunning = false;
            m_hasPendingPrewarm = false;
            if (m_stopEvent) {
                SetEvent(m_stopEvent);
            }
            m_wakeCv.notify_all();
            m_doneCv.notify_all();
            toJoin = std::move(m_worker);
        }
        if (toJoin.joinable() && toJoin.get_id() != std::this_thread::get_id()) {
            toJoin.join();
        }
    }

    ~DopusQueryCoordinator() {
        shutdown();
        if (m_stopEvent) {
            CloseHandle(m_stopEvent);
            m_stopEvent = nullptr;
        }
    }

private:
    DopusQueryCoordinator() {
        m_stopEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    }

    bool canServeCachedLocked(HWND rootHwnd, const std::wstring& titleNow,
                              uint64_t nowMs, uint64_t maxWarmAgeMs,
                              bool& outWantBgRefresh) const noexcept {
        outWantBgRefresh = false;
        if (!m_cacheValid || m_rawXmlBytes.empty() || nowMs < m_cachedAtMs) {
            return false;
        }
        const uint64_t ageMs = nowMs - m_cachedAtMs;
        if (ageMs > maxWarmAgeMs) {
            return false;
        }
        if (m_cachedForHwnd == rootHwnd) {
            if (m_cachedTitleSnapshot != titleNow) {
                return false;
            }
            if (ageMs >= kDopusCacheBgRefreshThresholdMs && !m_inFlight && !m_shuttingDown) {
                outWantBgRefresh = true;
            }
            return true;
        }
        return ageMs <= kDopusCacheFreshTtlMs;
    }

    std::string executeAndStore(HWND rootHwnd, const std::wstring& titleSnapshot, uint32_t budgetMs) noexcept {
        struct InFlightReset {
            DopusQueryCoordinator* self;
            ~InFlightReset() {
                if (self) {
                    std::lock_guard lock(self->m_mutex);
                    self->m_inFlight = false;
                    self->m_doneCv.notify_all();
                }
            }
        } guard{this};

        const std::string rawBytes = runDopusRtExportXml(rootHwnd, budgetMs, m_stopEvent);
        {
            std::lock_guard lock(m_mutex);
            if (!rawBytes.empty()) {
                m_cachedAtMs = GetTickCount64();
                m_cachedForHwnd = rootHwnd;
                m_cachedTitleSnapshot = titleSnapshot;
                m_rawXmlBytes = rawBytes;
                m_cacheValid = true;
                m_lastFailedHwnd = nullptr;
                m_lastFailedAtMs = 0;
                ++m_generation;
            } else {
                m_lastFailedHwnd = rootHwnd;
                m_lastFailedAtMs = GetTickCount64();
            }
            m_inFlight = false;
            guard.self = nullptr;
            m_doneCv.notify_all();
        }
        return rawBytes;
    }

    void ensureWorkerStartedLocked() {
        if (m_workerRunning || m_shuttingDown) return;
        m_workerRunning = true;
        m_worker = std::thread(&DopusQueryCoordinator::workerLoop, this);
    }

    void workerLoop() {
        while (true) {
            HWND targetHwnd = nullptr;
            uint32_t timeoutMs = 260;
            {
                std::unique_lock lock(m_mutex);
                m_wakeCv.wait(lock, [this]() {
                    return !m_workerRunning || m_shuttingDown || m_hasPendingPrewarm;
                });
                if (!m_workerRunning || m_shuttingDown) break;
                if (m_inFlight) {
                    m_hasPendingPrewarm = false;
                    continue;
                }
                targetHwnd = m_pendingPrewarmHwnd;
                timeoutMs = m_pendingPrewarmTimeoutMs;
                m_hasPendingPrewarm = false;
                m_inFlight = true;
            }

            if (targetHwnd && IsWindow(targetHwnd)) {
                const std::wstring titleNow = readTopWindowTitleFast(targetHwnd);
                (void)executeAndStore(targetHwnd, titleNow, timeoutMs);
            } else {
                std::lock_guard lock(m_mutex);
                m_inFlight = false;
                m_doneCv.notify_all();
            }
        }
    }

    std::mutex m_mutex;
    std::condition_variable m_wakeCv;
    std::condition_variable m_doneCv;
    std::thread m_worker;
    HANDLE m_stopEvent = nullptr;

    bool m_workerRunning = false;
    bool m_shuttingDown = false;
    bool m_hasPendingPrewarm = false;
    bool m_inFlight = false;

    HWND m_pendingPrewarmHwnd = nullptr;
    uint32_t m_pendingPrewarmTimeoutMs = 260;

    bool m_cacheValid = false;
    uint64_t m_cachedAtMs = 0;
    uint64_t m_generation = 0;
    HWND m_cachedForHwnd = nullptr;
    std::wstring m_cachedTitleSnapshot;
    std::string m_rawXmlBytes;

    HWND m_lastFailedHwnd = nullptr;
    uint64_t m_lastFailedAtMs = 0;
};

}  // namespace

bool isDirectoryOpusPathControlClass(std::wstring_view className) noexcept {
    return equalsAsciiIgnoreCase(className, L"dopus.pathfield") ||
           equalsAsciiIgnoreCase(className, L"dopus.lister.pathfield") ||
           equalsAsciiIgnoreCase(className, L"dopus.breadcrumb") ||
           equalsAsciiIgnoreCase(className, L"dopus.lister.breadcrumb");
}

bool isDirectoryOpusWindow(HWND hwnd) noexcept {
    HWND root = resolveRootWindowFast(hwnd);
    if (!root) return false;
    wchar_t cls[96]{};
    const int clsLen = GetClassNameW(root, cls, static_cast<int>(std::size(cls)));
    const std::wstring_view clsView = (clsLen > 0)
        ? std::wstring_view(cls, static_cast<size_t>(clsLen))
        : std::wstring_view{};
    if (equalsAsciiIgnoreCase(clsView, L"dopus.lister")) {
        return true;
    }
    if (clsView == L"#32770" || clsView == L"CabinetWClass" || clsView == L"ExploreWClass" ||
        clsView == L"Progman" || clsView == L"WorkerW" || clsView == L"Shell_TrayWnd") {
        return false;
    }
    try {
        std::string proc = WinUtils::getProcessNameFromWindow(root);
        if (proc.empty()) return false;
        std::transform(proc.begin(), proc.end(), proc.begin(),
                       [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
        return proc == "dopus.exe";
    } catch (...) {
        return false;
    }
}

std::wstring buildDopusRtInfoPathsCommandLine(
    std::wstring_view dopusRtExePath,
    std::wstring_view outputXmlPath) {
    std::wstring cmd;
    cmd.reserve(dopusRtExePath.size() + outputXmlPath.size() + 24);
    cmd.push_back(L'"');
    cmd.append(dopusRtExePath);
    cmd.append(L"\" /info ");

    bool needsQuotes = false;
    for (wchar_t ch : outputXmlPath) {
        if (std::iswspace(ch) || ch == L',' || ch == L';') {
            needsQuotes = true;
            break;
        }
    }
    if (needsQuotes) {
        cmd.push_back(L'"');
        cmd.append(outputXmlPath);
        cmd.append(L"\",paths");
    } else {
        cmd.append(outputXmlPath);
        cmd.append(L",paths");
    }
    return cmd;
}

std::wstring buildDirectoryOpusListSelArgs(const std::wstring& tempXmlPath) {
    std::wstring args;
    args.reserve(tempXmlPath.size() + 20);
    args.append(L"/info ");

    bool needsQuotes = false;
    for (wchar_t ch : tempXmlPath) {
        if (std::iswspace(ch) || ch == L',' || ch == L';') {
            needsQuotes = true;
            break;
        }
    }
    if (needsQuotes) {
        args.push_back(L'"');
        args.append(tempXmlPath);
        args.append(L"\",listsel");
    } else {
        args.append(tempXmlPath);
        args.append(L",listsel");
    }
    return args;
}

DirectoryOpusSnapshot parseDirectoryOpusPathsXml(std::string_view rawBytes, HWND targetListerHwnd) {
    DirectoryOpusSnapshot snap{};
    const std::wstring xml = decodeXmlBytesToWide(rawBytes);
    if (xml.empty()) return snap;

    struct ParsedEntry {
        std::wstring pathW;
        int priority = 0;
        size_t order = 0;
        bool matchedTarget = false;
    };
    std::vector<ParsedEntry> entries;
    const uint64_t targetVal = reinterpret_cast<uint64_t>(targetListerHwnd);
    bool sawTargetListerTag = false;
    bool hasValidTargetListerPath = false;

    // 兼容嵌套 <lister handle="0x..." active="1">...</lister> 与扁平 <path lister="0x..." ...> 两种结构
    std::wstring currentListerHandle;
    bool currentListerActive = false;

    size_t pos = 0;
    size_t seq = 0;
    while (pos < xml.size()) {
        const size_t lt = xml.find(L'<', pos);
        if (lt == std::wstring::npos || lt + 1 >= xml.size()) break;

        // 跳过 XML 注释 <!-- ... -->
        if (lt + 3 < xml.size() && xml[lt + 1] == L'!' && xml[lt + 2] == L'-' && xml[lt + 3] == L'-') {
            const size_t commentEnd = xml.find(L"-->", lt + 4);
            if (commentEnd == std::wstring::npos) break;
            pos = commentEnd + 3;
            continue;
        }
        // 跳过处理指令 <?xml ...?> 或 <!DOCTYPE ...>
        if (xml[lt + 1] == L'?' || xml[lt + 1] == L'!') {
            const size_t gt = xml.find(L'>', lt + 2);
            if (gt == std::wstring::npos) break;
            pos = gt + 1;
            continue;
        }

        const bool isClosingTag = (xml[lt + 1] == L'/');
        const size_t nameStart = lt + (isClosingTag ? 2u : 1u);
        size_t nameEnd = nameStart;
        while (nameEnd < xml.size() && !std::iswspace(xml[nameEnd]) &&
               xml[nameEnd] != L'>' && xml[nameEnd] != L'/') {
            ++nameEnd;
        }
        const std::wstring_view tagName(xml.data() + nameStart, nameEnd - nameStart);
        const size_t tagEnd = findTagEndRespectingQuotes(xml, nameEnd);
        if (tagEnd == std::wstring_view::npos) break;

        if (isClosingTag) {
            if (equalsAsciiIgnoreCase(tagName, L"lister")) {
                currentListerHandle.clear();
                currentListerActive = false;
            }
            pos = tagEnd + 1;
            continue;
        }

        const bool isSelfClosing = (tagEnd > nameEnd && xml[tagEnd - 1] == L'/');
        const size_t attrsEnd = isSelfClosing ? (tagEnd - 1) : tagEnd;
        const std::wstring_view attrs(xml.data() + nameEnd, attrsEnd - nameEnd);

        if (equalsAsciiIgnoreCase(tagName, L"lister")) {
            if (!isSelfClosing) {
                currentListerHandle = extractXmlAttribute(attrs, L"handle");
                if (currentListerHandle.empty()) currentListerHandle = extractXmlAttribute(attrs, L"lister");
                if (currentListerHandle.empty()) currentListerHandle = extractXmlAttribute(attrs, L"hwnd");
                if (currentListerHandle.empty()) currentListerHandle = extractXmlAttribute(attrs, L"id");
                currentListerActive = isAttrTruthy(extractXmlAttribute(attrs, L"active")) ||
                                      isAttrTruthy(extractXmlAttribute(attrs, L"active_lister")) ||
                                      isAttrTruthy(extractXmlAttribute(attrs, L"lister_active"));
            }
            pos = tagEnd + 1;
            continue;
        }

        if (!equalsAsciiIgnoreCase(tagName, L"path")) {
            pos = tagEnd + 1;
            continue;
        }

        std::wstring_view body;
        if (isSelfClosing) {
            pos = tagEnd + 1;
        } else {
            const size_t closePos = findAsciiIgnoreCase(xml, L"</path>", tagEnd + 1);
            if (closePos == std::wstring::npos) break;
            body = std::wstring_view(xml.data() + tagEnd + 1, closePos - (tagEnd + 1));
            pos = closePos + 7;
        }

        std::wstring listerAttr = extractXmlAttribute(attrs, L"lister");
        if (listerAttr.empty()) listerAttr = extractXmlAttribute(attrs, L"lister_hwnd");
        if (listerAttr.empty()) listerAttr = extractXmlAttribute(attrs, L"hwnd");
        if (listerAttr.empty()) listerAttr = currentListerHandle;
        const bool matchedTarget = matchesTargetHwndAttribute(listerAttr, targetVal);
        if (matchedTarget) {
            sawTargetListerTag = true;
        }

        const std::wstring unescapedBody = unescapeXmlEntities(body);
        std::wstring normalized = normalizeRealFilesystemPathW(unescapedBody);
        if (normalized.empty() && !isVirtualOpusUriW(unescapedBody)) {
            // 兼容自闭合 <path path="..." /> 或仅在 real_path / display_path 中提供物理路径的场景
            const std::wstring pathAttr = extractXmlAttribute(attrs, L"path");
            if (!pathAttr.empty() && !isVirtualOpusUriW(pathAttr)) {
                normalized = normalizeRealFilesystemPathW(pathAttr);
            }
            if (normalized.empty()) {
                const std::wstring realPathAttr = extractXmlAttribute(attrs, L"real_path");
                if (!realPathAttr.empty() && !isVirtualOpusUriW(realPathAttr)) {
                    normalized = normalizeRealFilesystemPathW(realPathAttr);
                }
            }
            if (normalized.empty()) {
                const std::wstring displayPathAttr = extractXmlAttribute(attrs, L"display_path");
                if (!displayPathAttr.empty() && !isVirtualOpusUriW(displayPathAttr)) {
                    normalized = normalizeRealFilesystemPathW(displayPathAttr);
                }
            }
        }
        if (normalized.empty()) continue;

        if (matchedTarget) {
            hasValidTargetListerPath = true;
        }

        const bool activeLister = currentListerActive ||
                                  isAttrTruthy(extractXmlAttribute(attrs, L"active_lister")) ||
                                  isAttrTruthy(extractXmlAttribute(attrs, L"lister_active"));
        // 关键修复 (#408)：DOpus 13 官方 XML 中右/下栏激活标签的 active_tab="2"，必须与 "1" 同等识别为活动标签
        const bool activeTab = isActiveTabAttrTruthy(extractXmlAttribute(attrs, L"active_tab")) ||
                               isActiveTabAttrTruthy(extractXmlAttribute(attrs, L"tab_active")) ||
                               isActiveTabAttrTruthy(extractXmlAttribute(attrs, L"active"));

        // 关键修复 (#408)：DOpus 13 官方 XML 使用 tab_state="1" 表示 Source、"2" 表示 Destination、"0" 表示 Off
        const std::wstring tabStateAttr = trimW(extractXmlAttribute(attrs, L"tab_state"));
        const std::wstring typeAttr = trimW(extractXmlAttribute(attrs, L"type"));
        const std::wstring sideAttr = trimW(extractXmlAttribute(attrs, L"side"));
        const bool isSource = tabStateAttr == L"1" ||
                              equalsAsciiIgnoreCase(tabStateAttr, L"source") ||
                              equalsAsciiIgnoreCase(tabStateAttr, L"src") ||
                              equalsAsciiIgnoreCase(typeAttr, L"source") ||
                              equalsAsciiIgnoreCase(typeAttr, L"src");
        const bool isDest = tabStateAttr == L"2" ||
                            equalsAsciiIgnoreCase(tabStateAttr, L"dest") ||
                            equalsAsciiIgnoreCase(tabStateAttr, L"destination") ||
                            equalsAsciiIgnoreCase(tabStateAttr, L"dst") ||
                            equalsAsciiIgnoreCase(typeAttr, L"dest") ||
                            equalsAsciiIgnoreCase(typeAttr, L"destination") ||
                            equalsAsciiIgnoreCase(typeAttr, L"dst");
        const bool hasExplicitRole = !tabStateAttr.empty() || !typeAttr.empty();
        const bool isLeftSide = (sideAttr == L"1") || equalsAsciiIgnoreCase(sideAttr, L"left");

        int score = 0;
        if (matchedTarget) score += 2000;
        if (activeLister) score += 400;
        if (activeTab) score += 150;
        if (isSource) {
            score += 100;
        } else if (!isDest) {
            score += (!hasExplicitRole && isLeftSide) ? 20 : 10;
        }

        entries.push_back(ParsedEntry{normalized, score, seq++, matchedTarget});
    }

    if (targetVal != 0 && sawTargetListerTag && !hasValidTargetListerPath) {
        snap.targetListerMatchedVirtualOnly = true;
    }

    if (entries.empty()) return snap;

    std::stable_sort(entries.begin(), entries.end(), [](const ParsedEntry& a, const ParsedEntry& b) {
        if (a.priority != b.priority) return a.priority > b.priority;
        return a.order < b.order;
    });

    std::unordered_set<std::wstring> seen;
    seen.reserve(entries.size());
    for (const auto& e : entries) {
        const std::wstring key = toLowerW(e.pathW);
        if (seen.insert(key).second) {
            snap.allOpenFoldersW.push_back(e.pathW);
        }
    }
    if (!snap.allOpenFoldersW.empty()) {
        snap.valid = true;
        // 若目标 Lister 在 XML 中明确存在但其全部标签均为虚拟路径（如 coll://），绝不借用后台其他 Lister 路径
        if (!snap.targetListerMatchedVirtualOnly) {
            snap.activeFolderW = snap.allOpenFoldersW.front();
        }
    }
    return snap;
}

std::vector<std::wstring> parseDirectoryOpusListSelXml(std::string_view rawBytes, HWND targetListerHwnd) {
    std::vector<std::wstring> results;
    const std::wstring xml = decodeXmlBytesToWide(rawBytes);
    if (xml.empty()) return results;

    auto isExplicitlyFalsy = [](std::wstring_view val) noexcept -> bool {
        const std::wstring trimmed = trimW(val);
        return trimmed == L"0" ||
               equalsAsciiIgnoreCase(trimmed, L"false") ||
               equalsAsciiIgnoreCase(trimmed, L"no");
    };

    auto extractDirAttr = [](std::wstring_view attrs) -> std::wstring {
        for (const wchar_t* attrName : {L"path", L"real_path", L"display_path", L"dir", L"folder"}) {
            const std::wstring val = extractXmlAttribute(attrs, attrName);
            if (!val.empty() && !isVirtualOpusUriW(val)) {
                std::wstring norm = normalizeRealFilesystemPathW(val);
                if (!norm.empty()) return norm;
            }
        }
        return {};
    };

    auto joinDirAndName = [](const std::wstring& dir, std::wstring_view rawName) -> std::wstring {
        if (dir.empty()) return {};
        std::wstring clean = trimW(stripBidiCharsW(rawName));
        if (clean.size() >= 2 && clean.front() == L'"' && clean.back() == L'"') {
            clean = trimW(std::wstring_view(clean).substr(1, clean.size() - 2));
        }
        if (clean.empty() || clean == L"." || clean == L".." || isVirtualOpusUriW(clean)) {
            return {};
        }
        if (clean.find(L'\\') != std::wstring::npos || clean.find(L'/') != std::wstring::npos ||
            clean.find(L':') != std::wstring::npos || clean.find(L'*') != std::wstring::npos ||
            clean.find(L'?') != std::wstring::npos || clean.find(L'<') != std::wstring::npos ||
            clean.find(L'>') != std::wstring::npos || clean.find(L'|') != std::wstring::npos) {
            return {};
        }
        std::wstring joined = dir;
        if (joined.back() != L'\\' && joined.back() != L'/') {
            joined.push_back(L'\\');
        }
        joined.append(clean);
        return normalizeRealFilesystemPathW(joined);
    };

    struct SelectedEntry {
        std::wstring pathW;
        int priority = 0;
        size_t order = 0;
        bool matchedTarget = false;
    };
    std::vector<SelectedEntry> entries;
    const uint64_t targetVal = reinterpret_cast<uint64_t>(targetListerHwnd);
    bool sawTargetListerTag = false;

    // 作用域上下文：兼容 <results><items lister="..." path="..."><item .../></items></results>
    // 与嵌套 <lister handle="..." active="1"><tab active="1" path="..."><item>/<selected>...</tab></lister>
    std::wstring currentListerHandle;
    bool currentListerActive = false;

    std::wstring currentItemsLister;
    std::wstring currentItemsDir;
    bool currentItemsActive = false;
    bool currentItemsSource = false;

    std::wstring currentTabLister;
    std::wstring currentTabDir;
    bool currentTabActive = false;
    bool currentTabSource = false;

    size_t pos = 0;
    size_t seq = 0;
    while (pos < xml.size()) {
        const size_t lt = xml.find(L'<', pos);
        if (lt == std::wstring::npos || lt + 1 >= xml.size()) break;

        if (lt + 3 < xml.size() && xml[lt + 1] == L'!' && xml[lt + 2] == L'-' && xml[lt + 3] == L'-') {
            const size_t commentEnd = xml.find(L"-->", lt + 4);
            if (commentEnd == std::wstring::npos) break;
            pos = commentEnd + 3;
            continue;
        }
        if (xml[lt + 1] == L'?' || xml[lt + 1] == L'!') {
            const size_t gt = xml.find(L'>', lt + 2);
            if (gt == std::wstring::npos) break;
            pos = gt + 1;
            continue;
        }

        const bool isClosingTag = (xml[lt + 1] == L'/');
        const size_t nameStart = lt + (isClosingTag ? 2u : 1u);
        size_t nameEnd = nameStart;
        while (nameEnd < xml.size() && !std::iswspace(xml[nameEnd]) &&
               xml[nameEnd] != L'>' && xml[nameEnd] != L'/') {
            ++nameEnd;
        }
        const std::wstring_view tagName(xml.data() + nameStart, nameEnd - nameStart);
        const size_t tagEnd = findTagEndRespectingQuotes(xml, nameEnd);
        if (tagEnd == std::wstring_view::npos) break;

        if (isClosingTag) {
            if (equalsAsciiIgnoreCase(tagName, L"lister")) {
                currentListerHandle.clear();
                currentListerActive = false;
            } else if (equalsAsciiIgnoreCase(tagName, L"items")) {
                currentItemsLister.clear();
                currentItemsDir.clear();
                currentItemsActive = false;
                currentItemsSource = false;
            } else if (equalsAsciiIgnoreCase(tagName, L"tab")) {
                currentTabLister.clear();
                currentTabDir.clear();
                currentTabActive = false;
                currentTabSource = false;
            }
            pos = tagEnd + 1;
            continue;
        }

        const bool isSelfClosing = (tagEnd > nameEnd && xml[tagEnd - 1] == L'/');
        const size_t attrsEnd = isSelfClosing ? (tagEnd - 1) : tagEnd;
        const std::wstring_view attrs(xml.data() + nameEnd, attrsEnd - nameEnd);

        auto pickListerAttr = [&](std::wstring_view a) -> std::wstring {
            for (const wchar_t* k : {L"lister", L"lister_hwnd", L"hwnd", L"handle", L"id"}) {
                std::wstring v = extractXmlAttribute(a, k);
                if (!v.empty()) return v;
            }
            return {};
        };

        if (equalsAsciiIgnoreCase(tagName, L"lister")) {
            const std::wstring lh = pickListerAttr(attrs);
            if (matchesTargetHwndAttribute(lh, targetVal)) {
                sawTargetListerTag = true;
            }
            if (!isSelfClosing) {
                currentListerHandle = lh;
                currentListerActive = isAttrTruthy(extractXmlAttribute(attrs, L"active")) ||
                                      isAttrTruthy(extractXmlAttribute(attrs, L"active_lister")) ||
                                      isAttrTruthy(extractXmlAttribute(attrs, L"lister_active"));
            }
            pos = tagEnd + 1;
            continue;
        }

        if (equalsAsciiIgnoreCase(tagName, L"items")) {
            std::wstring lh = extractXmlAttribute(attrs, L"lister");
            if (lh.empty()) lh = extractXmlAttribute(attrs, L"lister_hwnd");
            if (lh.empty()) lh = extractXmlAttribute(attrs, L"hwnd");
            if (matchesTargetHwndAttribute(lh, targetVal)) {
                sawTargetListerTag = true;
            }
            if (!isSelfClosing) {
                currentItemsLister = lh;
                currentItemsDir = extractDirAttr(attrs);
                currentItemsActive = isActiveTabAttrTruthy(extractXmlAttribute(attrs, L"active_tab")) ||
                                     isActiveTabAttrTruthy(extractXmlAttribute(attrs, L"tab_active")) ||
                                     isActiveTabAttrTruthy(extractXmlAttribute(attrs, L"active"));
                const std::wstring st = trimW(extractXmlAttribute(attrs, L"tab_state"));
                const std::wstring tp = trimW(extractXmlAttribute(attrs, L"type"));
                currentItemsSource = st == L"1" ||
                                     equalsAsciiIgnoreCase(st, L"source") ||
                                     equalsAsciiIgnoreCase(tp, L"source");
            }
            pos = tagEnd + 1;
            continue;
        }

        if (equalsAsciiIgnoreCase(tagName, L"tab")) {
            std::wstring lh = extractXmlAttribute(attrs, L"lister");
            if (lh.empty()) lh = extractXmlAttribute(attrs, L"lister_hwnd");
            if (lh.empty()) lh = extractXmlAttribute(attrs, L"hwnd");
            if (matchesTargetHwndAttribute(lh, targetVal)) {
                sawTargetListerTag = true;
            }
            if (!isSelfClosing) {
                currentTabLister = lh;
                currentTabDir = extractDirAttr(attrs);
                currentTabActive = isActiveTabAttrTruthy(extractXmlAttribute(attrs, L"active_tab")) ||
                                   isActiveTabAttrTruthy(extractXmlAttribute(attrs, L"tab_active")) ||
                                   isActiveTabAttrTruthy(extractXmlAttribute(attrs, L"active"));
                const std::wstring st = trimW(extractXmlAttribute(attrs, L"tab_state"));
                const std::wstring tp = trimW(extractXmlAttribute(attrs, L"type"));
                currentTabSource = st == L"1" ||
                                   equalsAsciiIgnoreCase(st, L"source") ||
                                   equalsAsciiIgnoreCase(tp, L"source");
            }
            pos = tagEnd + 1;
            continue;
        }

        const bool isItemTag = equalsAsciiIgnoreCase(tagName, L"item");
        const bool isSelectedTag = equalsAsciiIgnoreCase(tagName, L"selected");
        if (!isItemTag && !isSelectedTag) {
            pos = tagEnd + 1;
            continue;
        }

        std::wstring_view body;
        if (isSelfClosing) {
            pos = tagEnd + 1;
        } else {
            const std::wstring closeTag = isItemTag ? L"</item>" : L"</selected>";
            const size_t closePos = findAsciiIgnoreCase(xml, closeTag, tagEnd + 1);
            if (closePos == std::wstring::npos) break;
            body = std::wstring_view(xml.data() + tagEnd + 1, closePos - (tagEnd + 1));
            // 兼容 <selected><item>...</item></selected> 容器形式与 <selected>C:\a.txt</selected> 叶子形式
            if (isSelectedTag && findAsciiIgnoreCase(body, L"<item", 0) != std::wstring_view::npos) {
                pos = tagEnd + 1;
                continue;
            }
            pos = closePos + closeTag.size();
        }

        // 若条目显式标记 sel="0" / selected="false"，跳过未选中项
        const std::wstring selAttr = extractXmlAttribute(attrs, L"sel");
        const std::wstring selectedAttr = extractXmlAttribute(attrs, L"selected");
        if ((!selAttr.empty() && isExplicitlyFalsy(selAttr)) ||
            (!selectedAttr.empty() && isExplicitlyFalsy(selectedAttr))) {
            continue;
        }

        std::wstring listerAttr = extractXmlAttribute(attrs, L"lister");
        if (listerAttr.empty()) listerAttr = extractXmlAttribute(attrs, L"lister_hwnd");
        if (listerAttr.empty()) listerAttr = extractXmlAttribute(attrs, L"hwnd");
        if (listerAttr.empty()) listerAttr = currentTabLister;
        if (listerAttr.empty()) listerAttr = currentItemsLister;
        if (listerAttr.empty()) listerAttr = currentListerHandle;

        const bool matchedTarget = matchesTargetHwndAttribute(listerAttr, targetVal);
        if (matchedTarget) {
            sawTargetListerTag = true;
        }

        std::wstring parentDir;
        for (const wchar_t* dirAttr : {L"dir", L"folder"}) {
            const std::wstring v = extractXmlAttribute(attrs, dirAttr);
            if (!v.empty() && !isVirtualOpusUriW(v)) {
                parentDir = normalizeRealFilesystemPathW(v);
                if (!parentDir.empty()) break;
            }
        }
        if (parentDir.empty()) parentDir = currentTabDir;
        if (parentDir.empty()) parentDir = currentItemsDir;

        std::wstring normalized;
        bool explicitVirtual = false;

        // 1. 优先尝试标签体文本（<item>C:\Path\a.txt</item> 或 <selected>C:\Path\a.txt</selected>）
        const std::wstring unescapedBody = unescapeXmlEntities(body);
        if (!unescapedBody.empty()) {
            if (isVirtualOpusUriW(unescapedBody)) {
                explicitVirtual = true;
            } else {
                normalized = normalizeRealFilesystemPathW(unescapedBody);
            }
        }

        // 2. 次选 path / fullpath / real_path / file 属性（DOpus 官方 listsel 标准字段）
        if (normalized.empty() && !explicitVirtual) {
            for (const wchar_t* attrName : {L"path", L"fullpath", L"real_path", L"file"}) {
                const std::wstring val = extractXmlAttribute(attrs, attrName);
                if (val.empty()) continue;
                if (isVirtualOpusUriW(val)) {
                    explicitVirtual = true;
                    break;
                }
                normalized = normalizeRealFilesystemPathW(val);
                if (!normalized.empty()) break;
            }
        }

        // 3. 回退 name 属性或相对文件名体文本 + 当前容器目录拼接
        if (normalized.empty() && !explicitVirtual) {
            const std::wstring nameAttr = extractXmlAttribute(attrs, L"name");
            if (!nameAttr.empty() && !isVirtualOpusUriW(nameAttr)) {
                normalized = normalizeRealFilesystemPathW(nameAttr);
                if (normalized.empty()) {
                    normalized = joinDirAndName(parentDir, nameAttr);
                }
            }
            if (normalized.empty() && !unescapedBody.empty()) {
                normalized = joinDirAndName(parentDir, unescapedBody);
            }
        }

        if (normalized.empty()) continue;

        const bool activeLister = currentListerActive ||
                                  isAttrTruthy(extractXmlAttribute(attrs, L"active_lister")) ||
                                  isAttrTruthy(extractXmlAttribute(attrs, L"lister_active"));
        const bool activeTab = currentTabActive || currentItemsActive ||
                               isActiveTabAttrTruthy(extractXmlAttribute(attrs, L"active_tab")) ||
                               isActiveTabAttrTruthy(extractXmlAttribute(attrs, L"tab_active")) ||
                               isActiveTabAttrTruthy(extractXmlAttribute(attrs, L"active"));
        const std::wstring itemTabState = trimW(extractXmlAttribute(attrs, L"tab_state"));
        const bool isSource = currentTabSource || currentItemsSource ||
                              itemTabState == L"1" ||
                              equalsAsciiIgnoreCase(itemTabState, L"source");

        int score = 0;
        if (matchedTarget) score += 2000;
        if (activeLister) score += 400;
        if (activeTab) score += 150;
        if (isSource) score += 100;

        entries.push_back(SelectedEntry{std::move(normalized), score, seq++, matchedTarget});
    }

    if (entries.empty()) return results;

    // 若明确指定 targetListerHwnd 且 XML 中存在该 Lister 节点，严格隔离目标 Lister 选中项避免跨窗串台
    if (targetVal != 0 && sawTargetListerTag) {
        entries.erase(
            std::remove_if(entries.begin(), entries.end(),
                           [](const SelectedEntry& e) { return !e.matchedTarget; }),
            entries.end());
        if (entries.empty()) return results;
    }

    std::stable_sort(entries.begin(), entries.end(), [](const SelectedEntry& a, const SelectedEntry& b) {
        if (a.priority != b.priority) return a.priority > b.priority;
        return a.order < b.order;
    });

    std::unordered_set<std::wstring> seen;
    seen.reserve(entries.size());
    results.reserve(entries.size());
    for (auto& e : entries) {
        const std::wstring key = toLowerW(e.pathW);
        if (seen.insert(key).second) {
            results.push_back(std::move(e.pathW));
        }
    }
    return results;
}

DirectoryOpusSnapshot tryGetCachedDirectoryOpusPaths(HWND dopusListerHwnd, uint64_t maxAgeMs) noexcept {
    HWND root = resolveRootWindowFast(dopusListerHwnd);
    if (!root) return {};
    return DopusQueryCoordinator::instance().tryGetCached(root, maxAgeMs);
}

DirectoryOpusSnapshot queryDirectoryOpusPaths(HWND dopusListerHwnd, uint32_t timeoutMs) noexcept {
    HWND root = resolveRootWindowFast(dopusListerHwnd);
    if (!root) return {};
    return DopusQueryCoordinator::instance().query(root, timeoutMs);
}

std::vector<std::wstring> queryDirectoryOpusSelectedFiles(HWND dopusListerHwnd, uint32_t timeoutMs) noexcept {
    try {
        HWND root = resolveRootWindowFast(dopusListerHwnd);
        if (!root || !isDirectoryOpusWindow(root)) return {};
        const std::string rawXml = runDopusRtExportXml(
            root,
            timeoutMs,
            DopusQueryCoordinator::instance().stopEventHandle(),
            DopusRtInfoCommand::ListSel);
        if (rawXml.empty()) return {};
        auto parsed = parseDirectoryOpusListSelXml(rawXml, root);
        LOG_DEBUG("Directory Opus listsel parsed: count={}", parsed.size());
        return parsed;
    } catch (...) {
        return {};
    }
}

void prewarmDirectoryOpusPathsAsync(HWND dopusListerHwnd, uint32_t timeoutMs) noexcept {
    HWND root = resolveRootWindowFast(dopusListerHwnd);
    if (!root || !isDirectoryOpusWindow(root)) return;
    DopusQueryCoordinator::instance().prewarmAsync(root, timeoutMs);
}

void shutdownDirectoryOpusHelper() noexcept {
    DopusQueryCoordinator::instance().shutdown();
}

void seedDirectoryOpusCacheForTest(std::string_view rawXmlBytes, HWND targetListerHwnd,
                                   std::wstring_view titleSnapshot, uint64_t ageOffsetMs) noexcept {
    DopusQueryCoordinator::instance().seedCacheForTest(rawXmlBytes, targetListerHwnd, titleSnapshot, ageOffsetMs);
}

void clearDirectoryOpusCacheForTest() noexcept {
    DopusQueryCoordinator::instance().clearCacheForTest();
}

}  // namespace tools3000::core
