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

namespace tools3000::core {

namespace {

constexpr uint32_t kMinDopusQueryTimeoutMs = 40;
constexpr uint32_t kMaxDopusQueryTimeoutMs = 600;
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
    return val == L"1" || equalsAsciiIgnoreCase(val, L"true") || equalsAsciiIgnoreCase(val, L"yes");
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
    std::wstring path = trimW(rawPath);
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

std::atomic<uint64_t> g_dopusTempSeq{0};

std::string runDopusRtExportXml(HWND dopusRootHwnd, uint32_t timeoutMs, HANDLE stopEvent) noexcept {
    try {
        const std::filesystem::path dopusRtPath = locateDopusRtBesideWindow(dopusRootHwnd);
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

        // 使用常规优先级（避免 BELOW_NORMAL_PRIORITY_CLASS 在杀软扫描与系统负载下饥饿超时）
        const BOOL created = CreateProcessW(
            dopusRtPath.c_str(),
            cmdLine.data(),
            nullptr,
            nullptr,
            FALSE,
            CREATE_NO_WINDOW,
            nullptr,
            dopusRtPath.parent_path().c_str(),
            &si,
            &pi);
        if (!created) {
            return {};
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
                LOG_DEBUG_L("Directory Opus 路径导出超时（{}ms），已安全回退至控件直读",
                            "Directory Opus dopusrt /info timed out ({}ms); falling back to child control read",
                            boundedMs);
            }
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
                prewarmAsync(rootHwnd, 260);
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
                prewarmAsync(rootHwnd, 260);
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
            return parseDirectoryOpusPathsXml(freshXml, rootHwnd);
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

    size_t pos = 0;
    size_t seq = 0;
    while (pos < xml.size()) {
        const size_t openPos = findAsciiIgnoreCase(xml, L"<path", pos);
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
        const size_t closePos = findAsciiIgnoreCase(xml, L"</path>", tagEnd + 1);
        if (closePos == std::wstring::npos) break;

        const std::wstring_view attrs(xml.data() + afterName, tagEnd - afterName);
        const std::wstring_view body(xml.data() + tagEnd + 1, closePos - (tagEnd + 1));
        pos = closePos + 7;

        std::wstring listerAttr = extractXmlAttribute(attrs, L"lister");
        if (listerAttr.empty()) listerAttr = extractXmlAttribute(attrs, L"lister_hwnd");
        if (listerAttr.empty()) listerAttr = extractXmlAttribute(attrs, L"hwnd");
        const bool matchedTarget = matchesTargetHwndAttribute(listerAttr, targetVal);
        if (matchedTarget) {
            sawTargetListerTag = true;
        }

        const std::wstring unescaped = unescapeXmlEntities(body);
        const std::wstring normalized = normalizeRealFilesystemPathW(unescaped);
        if (normalized.empty()) continue;

        if (matchedTarget) {
            hasValidTargetListerPath = true;
        }

        const bool activeLister = isAttrTruthy(extractXmlAttribute(attrs, L"active_lister")) ||
                                  isAttrTruthy(extractXmlAttribute(attrs, L"lister_active"));
        const bool activeTab = isAttrTruthy(extractXmlAttribute(attrs, L"active_tab")) ||
                               isAttrTruthy(extractXmlAttribute(attrs, L"tab_active")) ||
                               isAttrTruthy(extractXmlAttribute(attrs, L"active"));
        const std::wstring typeAttr = extractXmlAttribute(attrs, L"type");
        const std::wstring sideAttr = extractXmlAttribute(attrs, L"side");
        const bool isSource = equalsAsciiIgnoreCase(typeAttr, L"source") ||
                              equalsAsciiIgnoreCase(typeAttr, L"src") ||
                              (typeAttr.empty() &&
                               (sideAttr == L"1" || equalsAsciiIgnoreCase(sideAttr, L"left")));
        const bool isDest = equalsAsciiIgnoreCase(typeAttr, L"dest") ||
                            equalsAsciiIgnoreCase(typeAttr, L"destination") ||
                            equalsAsciiIgnoreCase(typeAttr, L"dst");

        int score = 0;
        if (matchedTarget) score += 1000;
        if (activeLister) score += 200;
        if (activeTab) score += 80;
        if (isSource) score += 40;
        else if (!isDest) score += 10;

        entries.push_back(ParsedEntry{normalized, score, seq++, matchedTarget});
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
        if (!(targetVal != 0 && sawTargetListerTag && !hasValidTargetListerPath)) {
            snap.activeFolderW = snap.allOpenFoldersW.front();
        }
    }
    return snap;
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
