#include "core/utils/DirectoryOpusHelper.h"

#include "core/logger/Logger.h"
#include "core/utils/WinUtils.h"

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cwctype>
#include <filesystem>
#include <fstream>
#include <mutex>
#include <unordered_set>

namespace tools3000::core {

namespace {

constexpr uint32_t kMinDopusQueryTimeoutMs = 40;
constexpr uint32_t kMaxDopusQueryTimeoutMs = 350;
constexpr uint64_t kDopusCacheTtlMs = 350;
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
    // UTF-8 BOM (EF BB BF)
    if (rawBytes.size() >= 3 &&
        static_cast<unsigned char>(rawBytes[0]) == 0xEF &&
        static_cast<unsigned char>(rawBytes[1]) == 0xBB &&
        static_cast<unsigned char>(rawBytes[2]) == 0xBF) {
        rawBytes.remove_prefix(3);
    }
    if (rawBytes.empty()) return {};
    const int needed = MultiByteToWideChar(
        CP_UTF8, 0, rawBytes.data(), static_cast<int>(rawBytes.size()), nullptr, 0);
    if (needed <= 0) return {};
    std::wstring out(static_cast<size_t>(needed), L'\0');
    MultiByteToWideChar(
        CP_UTF8, 0, rawBytes.data(), static_cast<int>(rawBytes.size()), out.data(), needed);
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
        while (pos < tagAttrs.size() && std::iswspace(tagAttrs[pos])) ++pos;
        if (pos >= tagAttrs.size()) break;
        const size_t nameStart = pos;
        while (pos < tagAttrs.size() && !std::iswspace(tagAttrs[pos]) && tagAttrs[pos] != L'=') ++pos;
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
            while (pos < tagAttrs.size() && !std::iswspace(tagAttrs[pos])) ++pos;
            val = tagAttrs.substr(valStart, pos - valStart);
        }
        if (equalsAsciiIgnoreCase(name, attrName)) {
            return unescapeXmlEntities(val);
        }
    }
    return {};
}

bool isAttrTruthy(std::wstring_view val) noexcept {
    return val == L"1" || equalsAsciiIgnoreCase(val, L"true") || equalsAsciiIgnoreCase(val, L"yes");
}

uint64_t parseHwndAttribute(std::wstring_view raw) noexcept {
    const std::wstring trimmed = trimW(raw);
    if (trimmed.empty()) return 0;
    try {
        size_t idx = 0;
        const int base = (trimmed.size() > 2 && trimmed[0] == L'0' &&
                          (trimmed[1] == L'x' || trimmed[1] == L'X')) ? 16 : 0;
        const uint64_t val = std::stoull(trimmed, &idx, base);
        return (idx == trimmed.size()) ? val : 0;
    } catch (...) {
        return 0;
    }
}

std::wstring normalizeRealFilesystemPathW(std::wstring_view rawPath) {
    std::wstring path = trimW(rawPath);
    if (path.size() >= 2 && path.front() == L'"' && path.back() == L'"') {
        path = trimW(std::wstring_view(path).substr(1, path.size() - 2));
    }
    if (path.size() < 2) return {};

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

std::filesystem::path locateDopusRtBesideWindow(HWND dopusHwnd) noexcept {
    try {
        DWORD pid = 0;
        GetWindowThreadProcessId(dopusHwnd, &pid);
        if (pid == 0) return {};
        HANDLE hProc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
        if (!hProc) return {};
        wchar_t exeBuf[1024]{};
        DWORD exeLen = static_cast<DWORD>(std::size(exeBuf));
        const BOOL ok = QueryFullProcessImageNameW(hProc, 0, exeBuf, &exeLen);
        CloseHandle(hProc);
        if (!ok || exeLen == 0) return {};

        const std::filesystem::path exePath(exeBuf, exeBuf + exeLen);
        const std::wstring exeNameLower = toLowerW(exePath.filename().wstring());
        if (exeNameLower != L"dopus.exe") return {};

        const std::filesystem::path rtPath = exePath.parent_path() / L"dopusrt.exe";
        std::error_code ec;
        if (std::filesystem::is_regular_file(rtPath, ec)) {
            return rtPath;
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

struct CachedDopusXml {
    std::mutex mutex;
    uint64_t cachedAtMs = 0;
    std::string rawXmlBytes;
    bool valid = false;
};

CachedDopusXml& dopusXmlCache() {
    static CachedDopusXml cache;
    return cache;
}

std::atomic<uint64_t> g_dopusTempSeq{0};

}  // namespace

bool isDirectoryOpusPathControlClass(std::wstring_view className) noexcept {
    return equalsAsciiIgnoreCase(className, L"dopus.pathfield") ||
           equalsAsciiIgnoreCase(className, L"dopus.lister.pathfield") ||
           equalsAsciiIgnoreCase(className, L"dopus.breadcrumb") ||
           equalsAsciiIgnoreCase(className, L"dopus.lister.breadcrumb");
}

DirectoryOpusSnapshot parseDirectoryOpusPathsXml(std::string_view rawBytes, HWND targetListerHwnd) {
    DirectoryOpusSnapshot snap{};
    const std::wstring xml = decodeXmlBytesToWide(rawBytes);
    if (xml.empty()) return snap;

    struct ParsedEntry {
        std::wstring pathW;
        int priority = 0;
        size_t order = 0;
    };
    std::vector<ParsedEntry> entries;
    const uint64_t targetVal = reinterpret_cast<uint64_t>(targetListerHwnd);

    size_t pos = 0;
    size_t seq = 0;
    while (pos < xml.size()) {
        const size_t openPos = xml.find(L"<path", pos);
        if (openPos == std::wstring::npos) break;
        const size_t afterName = openPos + 5;
        if (afterName >= xml.size()) break;
        const wchar_t nextCh = xml[afterName];
        if (nextCh != L'>' && nextCh != L'/' && !std::iswspace(nextCh)) {
            pos = afterName;
            continue;
        }
        const size_t tagEnd = xml.find(L'>', afterName);
        if (tagEnd == std::wstring::npos) break;
        if (tagEnd > afterName && xml[tagEnd - 1] == L'/') {
            pos = tagEnd + 1;
            continue;
        }
        const size_t closePos = xml.find(L"</path>", tagEnd + 1);
        if (closePos == std::wstring::npos) break;

        const std::wstring_view attrs(xml.data() + afterName, tagEnd - afterName);
        const std::wstring_view body(xml.data() + tagEnd + 1, closePos - (tagEnd + 1));
        pos = closePos + 7;

        const std::wstring unescaped = unescapeXmlEntities(body);
        const std::wstring normalized = normalizeRealFilesystemPathW(unescaped);
        if (normalized.empty()) continue;

        const uint64_t listerVal = parseHwndAttribute(extractXmlAttribute(attrs, L"lister"));
        const bool activeLister = isAttrTruthy(extractXmlAttribute(attrs, L"active_lister")) ||
                                  isAttrTruthy(extractXmlAttribute(attrs, L"lister_active"));
        const bool activeTab = isAttrTruthy(extractXmlAttribute(attrs, L"active_tab")) ||
                               isAttrTruthy(extractXmlAttribute(attrs, L"active"));
        const std::wstring typeAttr = extractXmlAttribute(attrs, L"type");
        const std::wstring sideAttr = extractXmlAttribute(attrs, L"side");
        const bool isSource = equalsAsciiIgnoreCase(typeAttr, L"source") ||
                              (typeAttr.empty() && sideAttr == L"1");
        const bool isDest = equalsAsciiIgnoreCase(typeAttr, L"dest") ||
                            equalsAsciiIgnoreCase(typeAttr, L"destination");

        int score = 0;
        if (targetVal != 0 && listerVal == targetVal) score += 1000;
        if (activeLister) score += 200;
        if (activeTab) score += 80;
        if (isSource) score += 40;
        else if (!isDest) score += 10;

        entries.push_back(ParsedEntry{normalized, score, seq++});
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
        snap.activeFolderW = snap.allOpenFoldersW.front();
    }
    return snap;
}

DirectoryOpusSnapshot queryDirectoryOpusPaths(HWND dopusListerHwnd, uint32_t timeoutMs) noexcept {
    try {
        if (!dopusListerHwnd || !IsWindow(dopusListerHwnd)) return {};

        const uint64_t nowMs = GetTickCount64();
        {
            auto& cache = dopusXmlCache();
            std::lock_guard lock(cache.mutex);
            if (cache.valid && nowMs >= cache.cachedAtMs &&
                (nowMs - cache.cachedAtMs) <= kDopusCacheTtlMs &&
                !cache.rawXmlBytes.empty()) {
                return parseDirectoryOpusPathsXml(cache.rawXmlBytes, dopusListerHwnd);
            }
        }

        const std::filesystem::path dopusRtPath = locateDopusRtBesideWindow(dopusListerHwnd);
        if (dopusRtPath.empty()) return {};

        wchar_t tempDirBuf[MAX_PATH + 1]{};
        const DWORD tempLen = GetTempPathW(static_cast<DWORD>(std::size(tempDirBuf)), tempDirBuf);
        if (tempLen == 0 || tempLen >= std::size(tempDirBuf)) return {};

        ScopedTempXmlFile tempXml{};
        const uint64_t seq = g_dopusTempSeq.fetch_add(1, std::memory_order_relaxed) + 1;
        tempXml.path = std::filesystem::path(tempDirBuf) /
                       (L"t3k_dopus_" + std::to_wstring(GetCurrentProcessId()) +
                        L"_" + std::to_wstring(seq) + L".xml");

        std::wstring cmdLine = L"\"" + dopusRtPath.wstring() + L"\" /info \"" +
                               tempXml.path.wstring() + L"\",paths";

        STARTUPINFOW si{};
        si.cb = sizeof(si);
        si.dwFlags = STARTF_USESHOWWINDOW;
        si.wShowWindow = SW_HIDE;
        PROCESS_INFORMATION pi{};

        const BOOL created = CreateProcessW(
            dopusRtPath.c_str(),
            cmdLine.data(),
            nullptr,
            nullptr,
            FALSE,
            CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS,
            nullptr,
            dopusRtPath.parent_path().c_str(),
            &si,
            &pi);
        if (!created) {
            return {};
        }

        const uint32_t boundedMs = std::clamp(timeoutMs, kMinDopusQueryTimeoutMs, kMaxDopusQueryTimeoutMs);
        const DWORD waitRes = WaitForSingleObject(pi.hProcess, boundedMs);
        if (waitRes == WAIT_TIMEOUT) {
            TerminateProcess(pi.hProcess, 1);
            CloseHandle(pi.hThread);
            CloseHandle(pi.hProcess);
            LOG_DEBUG_L("Directory Opus 路径导出超时（{}ms），已安全回退至控件直读",
                        "Directory Opus dopusrt /info timed out ({}ms); falling back to child control read",
                        boundedMs);
            return {};
        }
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
        if (waitRes != WAIT_OBJECT_0) return {};

        std::ifstream ifs(tempXml.path, std::ios::binary);
        if (!ifs.is_open()) return {};

        std::string rawBytes;
        rawBytes.resize(kMaxDopusXmlBytes);
        ifs.read(rawBytes.data(), static_cast<std::streamsize>(kMaxDopusXmlBytes));
        rawBytes.resize(static_cast<size_t>(ifs.gcount()));
        ifs.close();
        if (rawBytes.empty()) return {};

        {
            auto& cache = dopusXmlCache();
            std::lock_guard lock(cache.mutex);
            cache.cachedAtMs = GetTickCount64();
            cache.rawXmlBytes = rawBytes;
            cache.valid = true;
        }
        return parseDirectoryOpusPathsXml(rawBytes, dopusListerHwnd);
    } catch (...) {
        return {};
    }
}

}  // namespace tools3000::core
