#include "core/update/UpdateChecker.h"
#include "core/update/DownloadPolicy.h"
#include "core/update/Ed25519Verifier.h"
#include "core/update/PrefInsightPolicy.h"
#include "core/update/UpdateTrustPolicy.h"

#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/i18n/UiI18n.h"
#include "core/ipc/MessageBridge.h"
#include "core/logger/Logger.h"
#include "core/stats/StatsManager.h"
#include "core/utils/FileLocksmithEngine.h"
#include "core/utils/WinUtils.h"

#include <windows.h>
#include <objbase.h>
#include <shellapi.h>
#include <shlobj.h>
#include <wincrypt.h>
#include <winhttp.h>
#include <winioctl.h>

#include <algorithm>
#include <array>
#include <chrono>
#include <cctype>
#include <cwctype>
#include <cmath>
#include <cstdio>
#include <ctime>
#include <filesystem>
#include <fstream>
#include <limits>
#include <string>
#include <unordered_set>
#include <vector>

#include <nlohmann/json.hpp>

namespace tools3000::core {
namespace {

constexpr wchar_t GatewayHost[] = L"api.tools3000.org";
constexpr const char* GatewayOrigin = "https://api.tools3000.org";
constexpr const char* MirrorPublicOrigin = "https://dl.tools3000.org";
constexpr const char* MirrorReleasesPrefix = "https://dl.tools3000.org/releases/";
constexpr int DownloadProbeTimeoutMs = 2500;
constexpr uint64_t MinPlausibleReleaseProbeBytes = 1024ULL;
constexpr wchar_t GatewayRequestHeaders[] = L"Accept: application/json\r\n";
constexpr wchar_t GatewayInsightsUserAgent[] = L"Tools3000-Insights/1";
constexpr int GatewayTimeoutMs = 5500;
constexpr int EnvSlotStaggerDelayMs = 900;
constexpr int ModSlotStaggerDelayMs = 1800;
constexpr int PrefSlotStaggerDelayMs = 2700;
constexpr wchar_t ApiHost[] = L"api.github.com";
constexpr wchar_t LatestReleasePath[] =
    L"/repos/yuan278501381/Tools3000/releases/latest";
constexpr wchar_t AllReleasesPath[] =
    L"/repos/yuan278501381/Tools3000/releases?per_page=15";
constexpr wchar_t ReleaseWebHost[] = L"github.com";
constexpr wchar_t ReleaseWebLatestPath[] =
    L"/yuan278501381/Tools3000/releases/latest";
constexpr wchar_t RawGitHubHost[] = L"raw.githubusercontent.com";
constexpr wchar_t ScoopManifestPath[] =
    L"/yuan278501381/Tools3000/main/bucket/tools3000.json";
constexpr wchar_t RequestHeaders[] =
    L"Accept: application/vnd.github+json\r\n"
    L"X-GitHub-Api-Version: 2022-11-28\r\n";
constexpr int RequestTimeoutMs = 8000;
constexpr int DownloadConnectTimeoutMs = 12000;
constexpr int DownloadReceiveTimeoutMs = 30000;
constexpr size_t MaxResponseBytes = 1024 * 1024;
constexpr size_t MaxScoopManifestBytes = 256 * 1024;
constexpr uint64_t MaxInstallerBytes = 512ULL * 1024ULL * 1024ULL;
constexpr const char* DismissedVersionConfigKey = "/update/dismissedVersion";
constexpr const char* LastSeenVersionConfigKey = "/app/lastSeenVersion";
constexpr const char* ShowChangelogOnUpdateConfigKey = "/general/showChangelogOnUpdate";
constexpr const char* ReceiveBetaUpdatesConfigKey = "/general/receiveBetaUpdates";
constexpr const char* UpdateMirrorEnabledConfigKey = "/general/updateMirrorEnabled";
constexpr const char* AnonymousUpdatePingConfigKey = "/general/anonymousUpdatePing";
constexpr uint64_t MaxPreUpgradeBackupSingleFileBytes = 32ULL * 1024ULL * 1024ULL;
constexpr const char* FirstSeenUnixConfigKey = "/app/firstSeenUnix";
constexpr const char* LastPingDayConfigKey = "/update/lastPingDay";
constexpr const char* LastPingDayVersionConfigKey = "/update/lastPingDayVersion";
constexpr const char* LastPingWeekConfigKey = "/update/lastPingWeek";
constexpr const char* LastPingMonthConfigKey = "/update/lastPingMonth";
constexpr const char* LastEnvPingMonthConfigKey = "/update/lastEnvPingMonth";
constexpr const char* LastModPingMonthConfigKey = "/update/lastModPingMonth";
constexpr const char* LastModPingCatalogRevConfigKey = "/update/lastModPingCatalogRev";
constexpr const char* LastPrefInsightMonthConfigKey = "/update/lastPrefInsightMonth";
constexpr const char* OcrLastActiveBackendConfigKey = "/ocr/lastActiveBackend";
constexpr const char* SearchLastKnownTotalRecordsConfigKey = "/search/lastKnownTotalRecords";

using json = nlohmann::json;

bool isTruthyEnvVar(const wchar_t* name) noexcept {
    wchar_t buf[64]{};
    const DWORD len = GetEnvironmentVariableW(name, buf, static_cast<DWORD>(std::size(buf)));
    if (len == 0) {
        return false;
    }
    if (len >= std::size(buf)) {
        return true;
    }
    std::wstring val(buf, len);
    while (!val.empty() && std::iswspace(val.front())) val.erase(val.begin());
    while (!val.empty() && std::iswspace(val.back())) val.pop_back();
    if (val.empty()) {
        return false;
    }
    std::transform(val.begin(), val.end(), val.begin(), [](wchar_t ch) {
        return static_cast<wchar_t>(std::towlower(ch));
    });
    return val != L"0" && val != L"false" && val != L"no" && val != L"off";
}

std::wstring normalizeLowerPath(std::wstring path) {
    for (auto& ch : path) {
        if (ch == L'/') ch = L'\\';
        ch = static_cast<wchar_t>(std::towlower(ch));
    }
    while (path.size() > 3 && path.back() == L'\\') {
        path.pop_back();
    }
    return path;
}

bool isSandboxTestDataRoot() noexcept {
    wchar_t dataRootBuf[1024]{};
    const DWORD len = GetEnvironmentVariableW(L"TOOLS3000_DATA_ROOT", dataRootBuf,
                                              static_cast<DWORD>(std::size(dataRootBuf)));
    if (len == 0 || len >= std::size(dataRootBuf)) {
        return false;
    }
    const std::wstring normData = normalizeLowerPath(std::wstring(dataRootBuf, len));
    if (normData.empty()) {
        return false;
    }

    // 1. 指向系统临时目录 (%TEMP%) 下的隔离沙盒
    wchar_t tempBuf[MAX_PATH]{};
    const DWORD tempLen = GetTempPathW(MAX_PATH, tempBuf);
    if (tempLen > 0 && tempLen < MAX_PATH) {
        const std::wstring normTemp = normalizeLowerPath(std::wstring(tempBuf, tempLen));
        if (!normTemp.empty() && normData.starts_with(normTemp)) {
            return true;
        }
    }

    // 2. 指向仓库 build 产物沙盒或显式 E2E / harness / sandbox 隔离目录
    if (normData.find(L"\\build\\") != std::wstring::npos ||
        normData.find(L"e2e") != std::wstring::npos ||
        normData.find(L"harness") != std::wstring::npos ||
        normData.find(L"sandbox") != std::wstring::npos) {
        return true;
    }
    return false;
}

int64_t unixNow() {
    return static_cast<int64_t>(std::chrono::system_clock::to_time_t(
        std::chrono::system_clock::now()));
}

int64_t readFileCreationUnixSeconds(const std::filesystem::path& filePath) noexcept {
    if (filePath.empty()) {
        return 0;
    }
    WIN32_FILE_ATTRIBUTE_DATA attr{};
    if (!GetFileAttributesExW(filePath.c_str(), GetFileExInfoStandard, &attr)) {
        return 0;
    }
    ULARGE_INTEGER ft{};
    ft.LowPart = attr.ftCreationTime.dwLowDateTime;
    ft.HighPart = attr.ftCreationTime.dwHighDateTime;
    constexpr uint64_t kWindowsToUnixEpochTicks = 116444736000000000ULL;
    constexpr uint64_t kTicksPerSecond = 10000000ULL;
    if (ft.QuadPart <= kWindowsToUnixEpochTicks) {
        return 0;
    }
    return static_cast<int64_t>((ft.QuadPart - kWindowsToUnixEpochTicks) / kTicksPerSecond);
}

std::string toLowerAscii(std::string_view input) {
    std::string out(input);
    std::transform(out.begin(), out.end(), out.begin(), [](unsigned char ch) {
        return static_cast<char>(std::tolower(ch));
    });
    return out;
}

std::string trimAscii(std::string_view sv) {
    size_t s = 0;
    while (s < sv.size() && std::isspace(static_cast<unsigned char>(sv[s]))) ++s;
    size_t e = sv.size();
    while (e > s && std::isspace(static_cast<unsigned char>(sv[e - 1]))) --e;
    return std::string(sv.substr(s, e - s));
}

struct ParsedSemVer {
    std::vector<int> numeric;
    bool isPreRelease = false;
    int preChannelRank = 0; // 1 = alpha, 2 = beta, 3 = rc
    std::string preChannel;
    int preNumber = 0;
    std::string canonical;
};

int preReleaseChannelRank(std::string_view channelLower) noexcept {
    if (channelLower == "alpha") return 1;
    if (channelLower == "beta") return 2;
    if (channelLower == "rc") return 3;
    return 0;
}

ParsedSemVer parseSemVerFull(std::string_view input) {
    ParsedSemVer out{};
    if (input.empty()) return out;
    size_t i = 0;
    while (i < input.size()) {
        if (std::isdigit(static_cast<unsigned char>(input[i]))) {
            const size_t start = i;
            size_t end = i;
            while (end < input.size() &&
                   (std::isdigit(static_cast<unsigned char>(input[end])) || input[end] == '.')) {
                ++end;
            }
            while (end > start && input[end - 1] == '.') {
                --end;
            }
            const std::string numericStr(input.substr(start, end - start));
            std::vector<int> parts;
            size_t pStart = 0;
            bool ok = !numericStr.empty();
            while (ok && pStart < numericStr.size()) {
                const size_t pEnd = numericStr.find('.', pStart);
                const std::string part = numericStr.substr(pStart, pEnd - pStart);
                if (part.empty() || !std::all_of(part.begin(), part.end(), [](unsigned char ch) {
                        return std::isdigit(ch) != 0;
                    })) {
                    ok = false;
                    break;
                }
                try {
                    parts.push_back(std::stoi(part));
                } catch (...) {
                    ok = false;
                    break;
                }
                if (pEnd == std::string::npos) break;
                pStart = pEnd + 1;
            }
            if (ok && !parts.empty()) {
                out.numeric = std::move(parts);
                out.canonical = numericStr;

                // 严格识别标准预发布后缀: -(alpha|beta|rc).<digits>（不误吞 -Setup/-win-x64 等构建标识）
                if (end < input.size() && input[end] == '-') {
                    size_t chStart = end + 1;
                    size_t chEnd = chStart;
                    while (chEnd < input.size() &&
                           std::isalpha(static_cast<unsigned char>(input[chEnd]))) {
                        ++chEnd;
                    }
                    const std::string chanLower =
                        toLowerAscii(input.substr(chStart, chEnd - chStart));
                    const int rank = preReleaseChannelRank(chanLower);
                    if (rank > 0 && chEnd < input.size() && input[chEnd] == '.') {
                        size_t numStart = chEnd + 1;
                        size_t numEnd = numStart;
                        while (numEnd < input.size() &&
                               std::isdigit(static_cast<unsigned char>(input[numEnd]))) {
                            ++numEnd;
                        }
                        if (numEnd > numStart) {
                            try {
                                out.preNumber =
                                    std::stoi(std::string(input.substr(numStart, numEnd - numStart)));
                                out.isPreRelease = true;
                                out.preChannelRank = rank;
                                out.preChannel = chanLower;
                                out.canonical += "-" + chanLower + "." + std::to_string(out.preNumber);
                            } catch (...) {
                            }
                        }
                    }
                }
                return out;
            }
            i = end;
        } else {
            ++i;
        }
    }
    return out;
}

std::string extractVersionString(const std::string& input) {
    return parseSemVerFull(input).canonical;
}

std::vector<int> parseVersion(std::string version) {
    return parseSemVerFull(version).numeric;
}

std::string normalizeVersionTag(std::string_view raw) {
    const std::string extracted = extractVersionString(std::string(raw));
    if (!extracted.empty()) {
        return "v" + extracted;
    }
    return trimAscii(raw);
}

std::string parseStrictSemVerString(std::string_view raw) {
    std::string trimmed = trimAscii(raw);
    if (trimmed.empty()) return {};
    if (trimmed.front() == 'v' || trimmed.front() == 'V') {
        trimmed.erase(trimmed.begin());
    }
    if (trimmed.empty() || trimmed.size() > 64) return {};
    if (!std::isdigit(static_cast<unsigned char>(trimmed.front())) ||
        !std::isdigit(static_cast<unsigned char>(trimmed.back()))) {
        return {};
    }
    bool hasDot = false;
    bool prevDot = false;
    for (unsigned char ch : trimmed) {
        if (ch == '.') {
            if (prevDot) return {};
            hasDot = true;
            prevDot = true;
        } else if (std::isdigit(ch)) {
            prevDot = false;
        } else {
            return {};
        }
    }
    if (!hasDot) return {};
    if (parseVersion(trimmed).size() < 2) return {};
    return trimmed;
}

bool isSameVersionTag(std::string_view left, std::string_view right) {
    const std::string normLeft = normalizeVersionTag(left);
    const std::string normRight = normalizeVersionTag(right);
    return !normLeft.empty() && normLeft == normRight;
}

std::string readDismissedVersion() {
    return normalizeVersionTag(
        ConfigManager::instance().get<std::string>(DismissedVersionConfigKey, ""));
}

void writeDismissedVersion(const std::string& versionTag) {
    ConfigManager::instance().set(DismissedVersionConfigKey, versionTag);
}

bool hasInnoInstallerMarkerInRegistry(const std::filesystem::path& exeDir) noexcept {
    try {
        std::error_code ec;
        std::wstring normExe = std::filesystem::weakly_canonical(exeDir, ec).wstring();
        if (normExe.empty()) normExe = exeDir.wstring();
        while (!normExe.empty() && (normExe.back() == L'\\' || normExe.back() == L'/')) {
            normExe.pop_back();
        }
        if (normExe.empty()) return false;

        static constexpr const wchar_t* kUninstallKeys[] = {
            L"SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Tools3000_is1",
            L"SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Tools3000_is1",
            L"SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{8B6A3F14-7D2E-4E91-B5C3-300000000001}_is1",
            L"SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{8B6A3F14-7D2E-4E91-B5C3-300000000001}_is1"
        };
        const HKEY roots[] = {HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
        for (HKEY root : roots) {
            for (const wchar_t* subKey : kUninstallKeys) {
                HKEY hKey = nullptr;
                if (RegOpenKeyExW(root, subKey, 0, KEY_READ, &hKey) != ERROR_SUCCESS) {
                    continue;
                }
                wchar_t buf[MAX_PATH * 2]{};
                DWORD bytes = sizeof(buf) - sizeof(wchar_t);
                DWORD type = 0;
                const LONG rc = RegQueryValueExW(hKey, L"InstallLocation", nullptr, &type,
                                                 reinterpret_cast<LPBYTE>(buf), &bytes);
                RegCloseKey(hKey);
                if (rc != ERROR_SUCCESS || (type != REG_SZ && type != REG_EXPAND_SZ)) {
                    continue;
                }
                std::wstring regLoc(buf);
                while (!regLoc.empty() && (regLoc.back() == L'\\' || regLoc.back() == L'/')) {
                    regLoc.pop_back();
                }
                std::wstring normReg = std::filesystem::weakly_canonical(std::filesystem::path(regLoc), ec).wstring();
                if (normReg.empty()) normReg = regLoc;
                while (!normReg.empty() && (normReg.back() == L'\\' || normReg.back() == L'/')) {
                    normReg.pop_back();
                }
                if (!normReg.empty() && _wcsicmp(normExe.c_str(), normReg.c_str()) == 0) {
                    return true;
                }
            }
        }
    } catch (...) {
    }
    return false;
}

bool isRunningPortableMode() noexcept {
    try {
        return UpdateChecker::isPortableDirectory(WinUtils::getExeDirectory());
    } catch (...) {
    }
    return false;
}

std::wstring escapePowerShellSingleQuoted(const std::wstring& value) {
    std::wstring out;
    out.reserve(value.size() + 8);
    for (wchar_t ch : value) {
        if (ch == L'\'') {
            out += L"''";
        } else {
            out.push_back(ch);
        }
    }
    return out;
}

std::wstring resolvePowerShellExecutable() {
    wchar_t sysDir[MAX_PATH]{};
    const UINT len = GetSystemDirectoryW(sysDir, static_cast<UINT>(std::size(sysDir)));
    if (len > 0 && len < std::size(sysDir)) {
        const std::filesystem::path winPs =
            std::filesystem::path(std::wstring(sysDir, len)) / L"WindowsPowerShell" / L"v1.0" / L"powershell.exe";
        std::error_code ec;
        if (std::filesystem::exists(winPs, ec)) {
            return winPs.wstring();
        }
    }
    return L"powershell.exe";
}

std::filesystem::path getUpdatesDirectory() {
    auto dir = WinUtils::getAppDataDirectory() / L"updates";
    std::error_code ec;
    std::filesystem::create_directories(dir, ec);
    return dir;
}

bool isSafeAssetFileName(std::string_view name) noexcept {
    if (name.empty() || name.size() > 160) return false;
    for (unsigned char ch : name) {
        if (ch == '/' || ch == '\\' || ch == ':' || ch == '*' || ch == '?' ||
            ch == '"' || ch == '<' || ch == '>' || ch == '|' || ch < 0x20) {
            return false;
        }
    }
    return name.find("..") == std::string_view::npos;
}

std::string readRegistryWindowsProductName() {
    HKEY hKey = nullptr;
    if (RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            L"SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion",
            0,
            KEY_QUERY_VALUE,
            &hKey) != ERROR_SUCCESS) {
        return {};
    }
    wchar_t buf[128]{};
    DWORD bytes = sizeof(buf) - sizeof(wchar_t);
    DWORD type = 0;
    std::string result;
    if (RegQueryValueExW(hKey, L"ProductName", nullptr, &type, reinterpret_cast<LPBYTE>(buf), &bytes) == ERROR_SUCCESS &&
        (type == REG_SZ || type == REG_EXPAND_SZ)) {
        buf[std::size(buf) - 1] = L'\0';
        result = WinUtils::wstringToUtf8(buf);
    }
    RegCloseKey(hKey);
    return result;
}

std::string detectWindowsOsClass() noexcept {
    using RtlGetVersionFn = LONG(WINAPI*)(PRTL_OSVERSIONINFOW);
    HMODULE ntdll = GetModuleHandleW(L"ntdll.dll");
    if (!ntdll) return "w10";
    auto fn = reinterpret_cast<RtlGetVersionFn>(GetProcAddress(ntdll, "RtlGetVersion"));
    if (!fn) return "w10";

    RTL_OSVERSIONINFOEXW ovi{};
    ovi.dwOSVersionInfoSize = sizeof(ovi);
    if (fn(reinterpret_cast<PRTL_OSVERSIONINFOW>(&ovi)) != 0) {
        return "w10";
    }
    const bool isWorkstation = (ovi.wProductType == VER_NT_WORKSTATION);
    std::string productName;
    try {
        if (isWorkstation && ovi.dwMajorVersion >= 10) {
            productName = readRegistryWindowsProductName();
        }
    } catch (...) {
    }
    return UpdateChecker::classifyWindowsOsClass(
        ovi.dwMajorVersion, ovi.dwBuildNumber, isWorkstation, productName);
}

struct HttpsGetOutcome {
    DWORD statusCode = 0;
    std::string body;
    std::string error; // empty when read cleanly (even for non-200 HTTP codes)
    UtcCalendarBuckets serverBuckets{};
    bool hasServerBuckets = false;
};

HttpsGetOutcome fetchHttpsJsonGet(
    const wchar_t* host,
    const std::wstring& path,
    const wchar_t* extraHeaders,
    int timeoutMs,
    std::stop_token stopToken,
    std::mutex& requestMutex,
    void*& activeRequestSlot,
    const wchar_t* userAgent = L"Tools3000/1.0 (Update Checker)") {
    HttpsGetOutcome out{};
    out.error = "network";

    HINTERNET session = WinHttpOpen(
        userAgent, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
        WINHTTP_NO_PROXY_NAME, WINHTTP_NO_PROXY_BYPASS, 0);
    HINTERNET connection = nullptr;
    HINTERNET request = nullptr;
    bool requestRegistered = false;

    if (session) {
        WinHttpSetTimeouts(session, timeoutMs, timeoutMs, timeoutMs, timeoutMs);
        connection = WinHttpConnect(session, host, INTERNET_DEFAULT_HTTPS_PORT, 0);
    }
    if (connection && !stopToken.stop_requested()) {
        request = WinHttpOpenRequest(
            connection, L"GET", path.c_str(), nullptr, WINHTTP_NO_REFERER,
            WINHTTP_DEFAULT_ACCEPT_TYPES, WINHTTP_FLAG_SECURE);
    }
    if (request) {
        {
            std::lock_guard lock(requestMutex);
            if (!stopToken.stop_requested()) {
                activeRequestSlot = request;
                requestRegistered = true;
            }
        }
        if (!stopToken.stop_requested() &&
            WinHttpSendRequest(request, extraHeaders, std::numeric_limits<DWORD>::max(),
                               WINHTTP_NO_REQUEST_DATA, 0, 0, 0) &&
            WinHttpReceiveResponse(request, nullptr)) {
            DWORD statusCode = 0;
            DWORD statusSize = sizeof(statusCode);
            WinHttpQueryHeaders(request,
                                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                                WINHTTP_HEADER_NAME_BY_INDEX, &statusCode, &statusSize,
                                WINHTTP_NO_HEADER_INDEX);
            out.statusCode = statusCode;

            wchar_t bucketHdrBuf[96]{};
            DWORD bucketHdrBytes = sizeof(bucketHdrBuf);
            if (WinHttpQueryHeaders(
                    request,
                    WINHTTP_QUERY_CUSTOM,
                    L"X-Tools3000-Utc-Buckets",
                    bucketHdrBuf,
                    &bucketHdrBytes,
                    WINHTTP_NO_HEADER_INDEX) &&
                bucketHdrBytes >= sizeof(wchar_t)) {
                const size_t chars = (std::min)(
                    static_cast<size_t>(bucketHdrBytes / sizeof(wchar_t)),
                    std::size(bucketHdrBuf) - 1);
                bucketHdrBuf[chars] = L'\0';
                out.hasServerBuckets = UpdateChecker::parseServerUtcBucketsHeader(
                    WinUtils::wstringToUtf8(bucketHdrBuf), out.serverBuckets);
            }

            if (statusCode == 200) {
                std::string body;
                bool readOk = true;
                while (!stopToken.stop_requested()) {
                    DWORD available = 0;
                    if (!WinHttpQueryDataAvailable(request, &available)) {
                        readOk = false;
                        break;
                    }
                    if (available == 0) break;
                    if (body.size() + available > MaxResponseBytes) {
                        readOk = false;
                        out.error = "responseTooLarge";
                        break;
                    }
                    const size_t offset = body.size();
                    body.resize(offset + available);
                    DWORD bytesRead = 0;
                    if (!WinHttpReadData(request, body.data() + offset, available, &bytesRead)) {
                        readOk = false;
                        break;
                    }
                    body.resize(offset + bytesRead);
                    if (bytesRead == 0) break;
                }
                if (readOk && !stopToken.stop_requested()) {
                    out.body = std::move(body);
                    out.error.clear();
                }
            } else {
                out.error.clear();
            }
        }
    }

    bool requestClosedExternally = false;
    {
        std::lock_guard lock(requestMutex);
        if (requestRegistered) {
            if (activeRequestSlot == request) activeRequestSlot = nullptr;
            else requestClosedExternally = true;
        }
    }
    if (request && !requestClosedExternally) WinHttpCloseHandle(request);
    if (connection) WinHttpCloseHandle(connection);
    if (session) WinHttpCloseHandle(session);
    return out;
}

struct ParsedUrl {
    std::wstring host;
    std::wstring path;
    INTERNET_PORT port = INTERNET_DEFAULT_HTTPS_PORT;
    bool valid = false;
};

ParsedUrl crackHttpsUrl(std::string_view urlUtf8) {
    ParsedUrl out{};
    const std::wstring wUrl = WinUtils::utf8ToWstring(std::string(urlUtf8));
    URL_COMPONENTSW uc{};
    uc.dwStructSize = sizeof(uc);
    wchar_t hostBuf[256] = {};
    wchar_t pathBuf[2048] = {};
    uc.lpszHostName = hostBuf;
    uc.dwHostNameLength = static_cast<DWORD>(std::size(hostBuf));
    uc.lpszUrlPath = pathBuf;
    uc.dwUrlPathLength = static_cast<DWORD>(std::size(pathBuf));
    if (!WinHttpCrackUrl(wUrl.c_str(), static_cast<DWORD>(wUrl.size()), 0, &uc)) {
        return out;
    }
    if (uc.nScheme != INTERNET_SCHEME_HTTPS || uc.dwHostNameLength == 0) {
        return out;
    }
    out.host.assign(uc.lpszHostName, uc.dwHostNameLength);
    out.path.assign(uc.lpszUrlPath, uc.dwUrlPathLength);
    if (out.path.empty()) out.path = L"/";
    out.port = uc.nPort ? uc.nPort : INTERNET_DEFAULT_HTTPS_PORT;
    out.valid = true;
    return out;
}

bool fetchSmallHttpsText(
    std::string_view url,
    std::stop_token stopToken,
    std::mutex& reqMutex,
    void*& activeReqSlot,
    std::string& outBody) {
    if (!UpdateChecker::isTrustedReleaseDownloadUrl(url)) return false;
    const ParsedUrl parsed = crackHttpsUrl(url);
    if (!parsed.valid) return false;

    HINTERNET session = WinHttpOpen(
        L"Tools3000/1.0 (Update Checker)", WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
        WINHTTP_NO_PROXY_NAME, WINHTTP_NO_PROXY_BYPASS, 0);
    if (!session) return false;
    WinHttpSetTimeouts(session, RequestTimeoutMs, RequestTimeoutMs, RequestTimeoutMs, RequestTimeoutMs);
    DWORD redirectPolicy = WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP;
    WinHttpSetOption(session, WINHTTP_OPTION_REDIRECT_POLICY, &redirectPolicy, sizeof(redirectPolicy));

    HINTERNET connection = WinHttpConnect(session, parsed.host.c_str(), parsed.port, 0);
    HINTERNET request = nullptr;
    bool registered = false;
    bool ok = false;
    if (connection && !stopToken.stop_requested()) {
        request = WinHttpOpenRequest(
            connection, L"GET", parsed.path.c_str(), nullptr, WINHTTP_NO_REFERER,
            WINHTTP_DEFAULT_ACCEPT_TYPES, WINHTTP_FLAG_SECURE);
    }
    if (request) {
        {
            std::lock_guard lock(reqMutex);
            if (!stopToken.stop_requested()) {
                activeReqSlot = request;
                registered = true;
            }
        }
        if (!stopToken.stop_requested() &&
            WinHttpSendRequest(request, WINHTTP_NO_ADDITIONAL_HEADERS, 0, WINHTTP_NO_REQUEST_DATA, 0, 0, 0) &&
            WinHttpReceiveResponse(request, nullptr)) {
            DWORD statusCode = 0;
            DWORD statusSize = sizeof(statusCode);
            WinHttpQueryHeaders(request, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                                WINHTTP_HEADER_NAME_BY_INDEX, &statusCode, &statusSize, WINHTTP_NO_HEADER_INDEX);
            if (statusCode == 200) {
                outBody.clear();
                bool readOk = true;
                while (!stopToken.stop_requested()) {
                    DWORD avail = 0;
                    if (!WinHttpQueryDataAvailable(request, &avail)) { readOk = false; break; }
                    if (avail == 0) break;
                    if (outBody.size() + avail > MaxResponseBytes) { readOk = false; break; }
                    const size_t off = outBody.size();
                    outBody.resize(off + avail);
                    DWORD got = 0;
                    if (!WinHttpReadData(request, outBody.data() + off, avail, &got)) { readOk = false; break; }
                    outBody.resize(off + got);
                    if (got == 0) break;
                }
                ok = readOk && !stopToken.stop_requested();
            }
        }
    }
    bool closedExternally = false;
    {
        std::lock_guard lock(reqMutex);
        if (registered) {
            if (activeReqSlot == request) activeReqSlot = nullptr;
            else closedExternally = true;
        }
    }
    if (request && !closedExternally) WinHttpCloseHandle(request);
    if (connection) WinHttpCloseHandle(connection);
    if (session) WinHttpCloseHandle(session);
    return ok;
}

std::string resolveLatestVersionFromWebRedirect(
    std::stop_token stopToken,
    std::mutex& reqMutex,
    void*& activeReqSlot) {
    if (stopToken.stop_requested()) return {};

    HINTERNET session = WinHttpOpen(
        L"Tools3000/1.0 (Update Checker)", WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
        WINHTTP_NO_PROXY_NAME, WINHTTP_NO_PROXY_BYPASS, 0);
    if (!session) return {};
    WinHttpSetTimeouts(session, RequestTimeoutMs, RequestTimeoutMs, RequestTimeoutMs, RequestTimeoutMs);
    DWORD redirectPolicy = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
    WinHttpSetOption(session, WINHTTP_OPTION_REDIRECT_POLICY, &redirectPolicy, sizeof(redirectPolicy));

    HINTERNET connection = WinHttpConnect(session, ReleaseWebHost, INTERNET_DEFAULT_HTTPS_PORT, 0);
    HINTERNET request = nullptr;
    bool registered = false;
    std::string resolvedVersion;

    if (connection && !stopToken.stop_requested()) {
        request = WinHttpOpenRequest(
            connection, L"GET", ReleaseWebLatestPath, nullptr, WINHTTP_NO_REFERER,
            WINHTTP_DEFAULT_ACCEPT_TYPES, WINHTTP_FLAG_SECURE);
    }
    if (request) {
        WinHttpSetOption(request, WINHTTP_OPTION_REDIRECT_POLICY, &redirectPolicy, sizeof(redirectPolicy));
        {
            std::lock_guard lock(reqMutex);
            if (!stopToken.stop_requested()) {
                activeReqSlot = request;
                registered = true;
            }
        }
        if (!stopToken.stop_requested() &&
            WinHttpSendRequest(request, WINHTTP_NO_ADDITIONAL_HEADERS, 0,
                               WINHTTP_NO_REQUEST_DATA, 0, 0, 0) &&
            WinHttpReceiveResponse(request, nullptr)) {
            DWORD statusCode = 0;
            DWORD statusSize = sizeof(statusCode);
            WinHttpQueryHeaders(
                request, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                WINHTTP_HEADER_NAME_BY_INDEX, &statusCode, &statusSize,
                WINHTTP_NO_HEADER_INDEX);
            if (statusCode == 301 || statusCode == 302 || statusCode == 307 || statusCode == 308) {
                DWORD locBytes = 0;
                WinHttpQueryHeaders(
                    request, WINHTTP_QUERY_LOCATION, WINHTTP_HEADER_NAME_BY_INDEX,
                    WINHTTP_NO_OUTPUT_BUFFER, &locBytes, WINHTTP_NO_HEADER_INDEX);
                if (GetLastError() == ERROR_INSUFFICIENT_BUFFER &&
                    locBytes >= sizeof(wchar_t) && locBytes <= 8192) {
                    std::wstring locW((locBytes + sizeof(wchar_t) - 1) / sizeof(wchar_t), L'\0');
                    if (WinHttpQueryHeaders(
                            request, WINHTTP_QUERY_LOCATION, WINHTTP_HEADER_NAME_BY_INDEX,
                            locW.data(), &locBytes, WINHTTP_NO_HEADER_INDEX)) {
                        locW.resize(locBytes / sizeof(wchar_t));
                        while (!locW.empty() && locW.back() == L'\0') {
                            locW.pop_back();
                        }
                        resolvedVersion = UpdateChecker::parseReleaseTagFromRedirectLocation(
                            WinUtils::wstringToUtf8(locW));
                    }
                }
            }
        }
    }

    bool closedExternally = false;
    {
        std::lock_guard lock(reqMutex);
        if (registered) {
            if (activeReqSlot == request) activeReqSlot = nullptr;
            else closedExternally = true;
        }
    }
    if (request && !closedExternally) WinHttpCloseHandle(request);
    if (connection) WinHttpCloseHandle(connection);
    if (session) WinHttpCloseHandle(session);
    return resolvedVersion;
}

std::string resolveLatestVersionFromScoopManifest(
    std::stop_token stopToken,
    std::mutex& reqMutex,
    void*& activeReqSlot) {
    if (stopToken.stop_requested()) return {};

    HINTERNET session = WinHttpOpen(
        L"Tools3000/1.0 (Update Checker)", WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
        WINHTTP_NO_PROXY_NAME, WINHTTP_NO_PROXY_BYPASS, 0);
    if (!session) return {};
    WinHttpSetTimeouts(session, RequestTimeoutMs, RequestTimeoutMs, RequestTimeoutMs, RequestTimeoutMs);
    DWORD redirectPolicy = WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP;
    WinHttpSetOption(session, WINHTTP_OPTION_REDIRECT_POLICY, &redirectPolicy, sizeof(redirectPolicy));

    HINTERNET connection = WinHttpConnect(session, RawGitHubHost, INTERNET_DEFAULT_HTTPS_PORT, 0);
    HINTERNET request = nullptr;
    bool registered = false;
    std::string resolvedVersion;

    if (connection && !stopToken.stop_requested()) {
        request = WinHttpOpenRequest(
            connection, L"GET", ScoopManifestPath, nullptr, WINHTTP_NO_REFERER,
            WINHTTP_DEFAULT_ACCEPT_TYPES, WINHTTP_FLAG_SECURE);
    }
    if (request) {
        {
            std::lock_guard lock(reqMutex);
            if (!stopToken.stop_requested()) {
                activeReqSlot = request;
                registered = true;
            }
        }
        if (!stopToken.stop_requested() &&
            WinHttpSendRequest(request, WINHTTP_NO_ADDITIONAL_HEADERS, 0,
                               WINHTTP_NO_REQUEST_DATA, 0, 0, 0) &&
            WinHttpReceiveResponse(request, nullptr)) {
            DWORD statusCode = 0;
            DWORD statusSize = sizeof(statusCode);
            WinHttpQueryHeaders(
                request, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                WINHTTP_HEADER_NAME_BY_INDEX, &statusCode, &statusSize,
                WINHTTP_NO_HEADER_INDEX);
            if (statusCode == 200) {
                std::string body;
                bool readOk = true;
                while (!stopToken.stop_requested()) {
                    DWORD avail = 0;
                    if (!WinHttpQueryDataAvailable(request, &avail)) {
                        readOk = false;
                        break;
                    }
                    if (avail == 0) break;
                    if (body.size() + avail > MaxScoopManifestBytes) {
                        readOk = false;
                        break;
                    }
                    const size_t off = body.size();
                    body.resize(off + avail);
                    DWORD got = 0;
                    if (!WinHttpReadData(request, body.data() + off, avail, &got)) {
                        readOk = false;
                        break;
                    }
                    body.resize(off + got);
                    if (got == 0) break;
                }
                if (readOk && !stopToken.stop_requested()) {
                    resolvedVersion = UpdateChecker::parseLatestVersionFromScoopManifest(body);
                }
            }
        }
    }

    bool closedExternally = false;
    {
        std::lock_guard lock(reqMutex);
        if (registered) {
            if (activeReqSlot == request) activeReqSlot = nullptr;
            else closedExternally = true;
        }
    }
    if (request && !closedExternally) WinHttpCloseHandle(request);
    if (connection) WinHttpCloseHandle(connection);
    if (session) WinHttpCloseHandle(session);
    return resolvedVersion;
}

void cleanupOldUpdateFiles(const std::filesystem::path& updatesDir, const std::wstring& keepFileName) {
    std::error_code ec;
    for (const auto& entry : std::filesystem::directory_iterator(updatesDir, ec)) {
        if (!entry.is_regular_file()) continue;
        const std::wstring name = entry.path().filename().wstring();
        if (!keepFileName.empty() && _wcsicmp(name.c_str(), keepFileName.c_str()) == 0) {
            continue;
        }
        std::filesystem::remove(entry.path(), ec);
    }
}

bool isOfficialGitHubDownloadUrl(std::string_view url) noexcept {
    try {
        const std::string low = toLowerAscii(trimAscii(url));
        if (low.rfind("https://", 0) != 0) return false;
        if (low.rfind("https://github.com/yuan278501381/tools3000/", 0) == 0) {
            return true;
        }
        const size_t hostStart = 8;
        const size_t slash = low.find('/', hostStart);
        const std::string_view host = (slash == std::string::npos)
            ? std::string_view(low).substr(hostStart)
            : std::string_view(low).substr(hostStart, slash - hostStart);
        return host == "objects.githubusercontent.com" ||
               host == "release-assets.githubusercontent.com" ||
               host == "github-releases.githubusercontent.com";
    } catch (...) {
        return false;
    }
}

bool isSafeMirrorPathSegment(std::string_view seg) noexcept {
    if (seg.empty() || seg.size() > 160) return false;
    if (seg.find("..") != std::string_view::npos ||
        seg.find('/') != std::string_view::npos ||
        seg.find('\\') != std::string_view::npos ||
        seg.find('?') != std::string_view::npos ||
        seg.find('#') != std::string_view::npos) {
        return false;
    }
    for (unsigned char ch : seg) {
        if (ch <= 0x20 || ch == 0x7f) return false;
    }
    return true;
}

DownloadSourceProbe probeDownloadUrl(
    const std::string& url,
    bool isMirror,
    int timeoutMs,
    std::stop_token stopToken) {
    DownloadSourceProbe probe{};
    probe.url = url;
    probe.isMirror = isMirror;
    if (stopToken.stop_requested() || !UpdateChecker::isTrustedReleaseDownloadUrl(url)) {
        return probe;
    }
    const ParsedUrl parsed = crackHttpsUrl(url);
    if (!parsed.valid) {
        return probe;
    }

    const auto startedAt = std::chrono::steady_clock::now();
    HINTERNET session = WinHttpOpen(
        L"Tools3000/1.0 (Update Mirror Probe)", WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
        WINHTTP_NO_PROXY_NAME, WINHTTP_NO_PROXY_BYPASS, 0);
    if (!session) {
        return probe;
    }
    WinHttpSetTimeouts(session, timeoutMs, timeoutMs, timeoutMs, timeoutMs);
    DWORD redirectPolicy = WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP;
    WinHttpSetOption(session, WINHTTP_OPTION_REDIRECT_POLICY, &redirectPolicy, sizeof(redirectPolicy));

    HINTERNET connection = WinHttpConnect(session, parsed.host.c_str(), parsed.port, 0);
    HINTERNET request = nullptr;
    if (connection && !stopToken.stop_requested()) {
        request = WinHttpOpenRequest(
            connection, L"GET", parsed.path.c_str(), nullptr, WINHTTP_NO_REFERER,
            WINHTTP_DEFAULT_ACCEPT_TYPES, WINHTTP_FLAG_SECURE);
    }

    std::mutex reqCloseMu;
    bool closedByStop = false;
    if (request) {
        std::stop_callback stopAbort(stopToken, [&]() {
            std::lock_guard lk(reqCloseMu);
            if (!closedByStop && request) {
                closedByStop = true;
                WinHttpCloseHandle(request);
            }
        });

        constexpr DWORD sampleSize = 128 * 1024;
        const auto range = L"Range: bytes=0-" + std::to_wstring(sampleSize - 1) + L"\r\n";
        if (!stopToken.stop_requested() &&
            WinHttpSendRequest(request, range.c_str(), static_cast<DWORD>(range.size()), WINHTTP_NO_REQUEST_DATA, 0, 0, 0) &&
            WinHttpReceiveResponse(request, nullptr)) {
            DWORD statusCode = 0;
            DWORD statusSize = sizeof(statusCode);
            if (WinHttpQueryHeaders(
                    request, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                    WINHTTP_HEADER_NAME_BY_INDEX, &statusCode, &statusSize, WINHTTP_NO_HEADER_INDEX)) {
                probe.statusCode = statusCode;
                if (statusCode == 206) {
                    wchar_t header[128]{};
                    DWORD size = sizeof(header);
                    uint64_t start = 0, end = 0;
                    probe.ok = WinHttpQueryHeaders(request, WINHTTP_QUERY_CONTENT_RANGE,
                        WINHTTP_HEADER_NAME_BY_INDEX, header, &size, WINHTTP_NO_HEADER_INDEX) &&
                        UpdateChecker::parseContentRangeHeader(WinUtils::wstringToUtf8(header),
                            start, end, probe.contentLength) && start == 0 && end < sampleSize &&
                        probe.contentLength >= MinPlausibleReleaseProbeBytes && probe.contentLength <= MaxInstallerBytes;
                } else if (statusCode == 200) {
                    wchar_t clBuf[64] = {};
                    DWORD clSize = sizeof(clBuf);
                    if (WinHttpQueryHeaders(
                            request, WINHTTP_QUERY_CONTENT_LENGTH,
                            WINHTTP_HEADER_NAME_BY_INDEX, clBuf, &clSize, WINHTTP_NO_HEADER_INDEX)) {
                        try {
                            probe.contentLength = std::stoull(std::wstring(clBuf));
                        } catch (...) {
                            probe.contentLength = 0;
                        }
                    }
                    probe.ok = (probe.contentLength == 0 ||
                                (probe.contentLength >= MinPlausibleReleaseProbeBytes &&
                                 probe.contentLength <= MaxInstallerBytes));
                }
                if (probe.ok) {
                    // Proxy negotiation and redirects can exceed a single WinHTTP
                    // timeout. Give the body its own sample window after headers.
                    const auto bodyStart = std::chrono::steady_clock::now();
                    std::array<char, 16384> buffer{};
                    DWORD received = 0;
                    while (received < sampleSize && !stopToken.stop_requested() &&
                           std::chrono::steady_clock::now() - bodyStart < std::chrono::milliseconds(timeoutMs)) {
                        DWORD got = 0;
                        if (!WinHttpReadData(request, buffer.data(),
                                (std::min)(sampleSize - received, static_cast<DWORD>(buffer.size())), &got) || !got) break;
                        received += got;
                    }
                    const auto us = std::chrono::duration_cast<std::chrono::microseconds>(
                        std::chrono::steady_clock::now() - bodyStart).count();
                    probe.ok = received > 0;
                    probe.bytesPerSecond = received * 1000000ULL / (std::max)(us, int64_t{1000});
                }
            }
        }
        {
            std::lock_guard lk(reqCloseMu);
            if (!closedByStop) {
                closedByStop = true;
                WinHttpCloseHandle(request);
            }
        }
    }
    if (connection) WinHttpCloseHandle(connection);
    WinHttpCloseHandle(session);

    probe.latencyMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now() - startedAt).count();
    return probe;
}

struct SelectedReleaseAsset {
    std::string assetName;
    std::string downloadUrl;
    std::string mirrorDownloadUrl;
    std::string checksumUrl;
    uint64_t sizeBytes = 0;
};

SelectedReleaseAsset pickBestAsset(const json& releaseObj, bool portableMode) {
    SelectedReleaseAsset picked{};
    if (!releaseObj.contains("assets") || !releaseObj["assets"].is_array()) return picked;

    const std::string tagName = releaseObj.value("tag_name", "");

#if defined(_M_ARM64) || defined(__aarch64__)
    const bool wantArm64 = true;
#else
    const bool wantArm64 = false;
#endif

    int bestScore = -1;
    for (const auto& asset : releaseObj["assets"]) {
        if (!asset.is_object()) continue;
        const std::string name = asset.value("name", "");
        const std::string url = asset.value("browser_download_url", "");
        if (!isSafeAssetFileName(name) || !isOfficialGitHubDownloadUrl(url)) {
            continue;
        }
        const std::string low = toLowerAscii(name);
        if (low.find("sha256") != std::string::npos && low.ends_with(".txt")) {
            picked.checksumUrl = url;
            continue;
        }

        const bool isArmAsset = (low.find("arm64") != std::string::npos);
        const bool isSetupExe = low.ends_with(".exe") && low.find("setup") != std::string::npos;
        const bool isPortableZip = low.ends_with(".zip") && low.find("portable") != std::string::npos;
        if (!isSetupExe && !isPortableZip) continue;
        if (wantArm64 && !isArmAsset) continue;
        if (!wantArm64 && isArmAsset) continue;

        int score = 0;
        if (portableMode && isPortableZip) score = 100;
        else if (!portableMode && isSetupExe) score = 100;
        else score = 40;

        if (score > bestScore) {
            bestScore = score;
            picked.assetName = name;
            picked.downloadUrl = url;
            picked.sizeBytes = asset.value("size", uint64_t{0});

            const std::string rawMirror = asset.value("mirror_download_url", "");
            if (!rawMirror.empty() && UpdateChecker::isTrustedMirrorDownloadUrl(rawMirror)) {
                picked.mirrorDownloadUrl = trimAscii(rawMirror);
            } else {
                picked.mirrorDownloadUrl = UpdateChecker::buildCandidateMirrorDownloadUrl(tagName, name);
            }
        }
    }
    return picked;
}

bool sleepInterruptibleMs(int totalMs, std::stop_token stopToken) {
    constexpr int kSliceMs = 50;
    int elapsed = 0;
    while (elapsed < totalMs) {
        if (stopToken.stop_requested()) return false;
        const int step = (std::min)(kSliceMs, totalMs - elapsed);
        std::this_thread::sleep_for(std::chrono::milliseconds(step));
        elapsed += step;
    }
    return !stopToken.stop_requested();
}

bool queryHandleIsRotational(HANDLE hTarget, bool& outRotational) noexcept {
    STORAGE_PROPERTY_QUERY seekQuery{};
    seekQuery.PropertyId = StorageDeviceSeekPenaltyProperty;
    seekQuery.QueryType = PropertyStandardQuery;
    DEVICE_SEEK_PENALTY_DESCRIPTOR seekDesc{};
    DWORD returned = 0;
    if (DeviceIoControl(
            hTarget,
            IOCTL_STORAGE_QUERY_PROPERTY,
            &seekQuery,
            sizeof(seekQuery),
            &seekDesc,
            sizeof(seekDesc),
            &returned,
            nullptr) &&
        returned >= sizeof(seekDesc)) {
        outRotational = (seekDesc.IncursSeekPenalty != FALSE);
        return true;
    }

    STORAGE_PROPERTY_QUERY trimQuery{};
    trimQuery.PropertyId = StorageDeviceTrimProperty;
    trimQuery.QueryType = PropertyStandardQuery;
    DEVICE_TRIM_DESCRIPTOR trimDesc{};
    returned = 0;
    if (DeviceIoControl(
            hTarget,
            IOCTL_STORAGE_QUERY_PROPERTY,
            &trimQuery,
            sizeof(trimQuery),
            &trimDesc,
            sizeof(trimDesc),
            &returned,
            nullptr) &&
        returned >= sizeof(trimDesc)) {
        outRotational = (trimDesc.TrimEnabled == FALSE);
        return true;
    }
    return false;
}

bool queryHandleBusType(HANDLE hTarget, uint32_t& outBusType) noexcept {
    STORAGE_PROPERTY_QUERY devQuery{};
    devQuery.PropertyId = StorageDeviceProperty;
    devQuery.QueryType = PropertyStandardQuery;
    std::array<BYTE, 512> buf{};
    DWORD returned = 0;
    if (DeviceIoControl(
            hTarget,
            IOCTL_STORAGE_QUERY_PROPERTY,
            &devQuery,
            sizeof(devQuery),
            buf.data(),
            static_cast<DWORD>(buf.size()),
            &returned,
            nullptr) &&
        returned >= sizeof(STORAGE_DEVICE_DESCRIPTOR)) {
        const auto* desc = reinterpret_cast<const STORAGE_DEVICE_DESCRIPTOR*>(buf.data());
        outBusType = static_cast<uint32_t>(desc->BusType);
        return true;
    }
    return false;
}

std::string detectFixedDiskTopology() noexcept {
    bool hasSsd = false;
    bool hasHdd = false;
    std::unordered_set<uint32_t> seenDisks;
    const DWORD mask = GetLogicalDrives();

    for (int i = 0; i < 26; ++i) {
        if ((mask & (1u << i)) == 0) continue;
        const wchar_t driveLetter = static_cast<wchar_t>(L'A' + i);
        const wchar_t rootPath[4] = {driveLetter, L':', L'\\', L'\0'};
        // 严格只探测本地固定盘 DRIVE_FIXED，排除 U 盘、光驱和网络映射盘
        if (GetDriveTypeW(rootPath) != DRIVE_FIXED) continue;

        const std::wstring volPath = std::wstring(L"\\\\.\\") + driveLetter + L":";
        HANDLE hVol = CreateFileW(
            volPath.c_str(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            nullptr,
            OPEN_EXISTING,
            0,
            nullptr);
        if (hVol == INVALID_HANDLE_VALUE) continue;

        bool hasDiskNum = false;
        uint32_t diskNum = 0;
        STORAGE_DEVICE_NUMBER devNum{};
        DWORD bytesRet = 0;
        if (DeviceIoControl(
                hVol,
                IOCTL_STORAGE_GET_DEVICE_NUMBER,
                nullptr,
                0,
                &devNum,
                sizeof(devNum),
                &bytesRet,
                nullptr)) {
            hasDiskNum = true;
            diskNum = static_cast<uint32_t>(devNum.DeviceNumber);
            if (!seenDisks.insert(diskNum).second) {
                CloseHandle(hVol);
                continue;
            }
        }

        // 关键准确性守卫：Windows 上外置 USB 移动硬盘与挂载 VHDX 也常报告 DRIVE_FIXED，
        // 必须检查 BusType 过滤外置 USB/SD/虚拟盘，且对 NVMe 总线直接强判为 SSD。
        uint32_t busType = 0;
        bool hasBusType = queryHandleBusType(hVol, busType);
        if (hasBusType && UpdateChecker::isExcludedExternalOrVirtualBusType(busType)) {
            CloseHandle(hVol);
            continue;
        }
        if (hasBusType && UpdateChecker::isDefiniteSsdBusType(busType)) {
            CloseHandle(hVol);
            hasSsd = true;
            if (hasSsd && hasHdd) break;
            continue;
        }

        bool isRotational = false;
        bool detected = queryHandleIsRotational(hVol, isRotational);
        CloseHandle(hVol);

        if ((!detected || !hasBusType) && hasDiskNum) {
            const std::wstring physPath = L"\\\\.\\PhysicalDrive" + std::to_wstring(diskNum);
            HANDLE hDisk = CreateFileW(
                physPath.c_str(),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                nullptr,
                OPEN_EXISTING,
                0,
                nullptr);
            if (hDisk != INVALID_HANDLE_VALUE) {
                if (!hasBusType && queryHandleBusType(hDisk, busType)) {
                    hasBusType = true;
                    if (UpdateChecker::isExcludedExternalOrVirtualBusType(busType)) {
                        CloseHandle(hDisk);
                        continue;
                    }
                    if (UpdateChecker::isDefiniteSsdBusType(busType)) {
                        CloseHandle(hDisk);
                        hasSsd = true;
                        if (hasSsd && hasHdd) break;
                        continue;
                    }
                }
                if (!detected) {
                    detected = queryHandleIsRotational(hDisk, isRotational);
                }
                CloseHandle(hDisk);
            }
        }

        if (detected) {
            if (isRotational) hasHdd = true;
            else hasSsd = true;
        }
        if (hasSsd && hasHdd) break;
    }

    return UpdateChecker::classifyDiskTopology(hasSsd, hasHdd);
}

void detectMonitorAndDpiBuckets(std::string& outMonBucket, std::string& outDpiBucket) noexcept {
    using GetDpiForMonitorFn = HRESULT(WINAPI*)(HMONITOR, int, UINT*, UINT*);
    struct MonitorProbeState {
        int count = 0;
        int maxDpiPercent = 100;
        GetDpiForMonitorFn getDpiForMonitor = nullptr;
    };

    HMODULE hShcore = LoadLibraryW(L"shcore.dll");
    MonitorProbeState state{};
    if (hShcore) {
        state.getDpiForMonitor = reinterpret_cast<GetDpiForMonitorFn>(
            GetProcAddress(hShcore, "GetDpiForMonitor"));
    }

    EnumDisplayMonitors(
        nullptr,
        nullptr,
        [](HMONITOR hMon, HDC, LPRECT, LPARAM lParam) -> BOOL {
            auto* st = reinterpret_cast<MonitorProbeState*>(lParam);
            if (!st) return FALSE;
            ++st->count;
            if (st->getDpiForMonitor) {
                UINT dpiX = 96;
                UINT dpiY = 96;
                // MDT_EFFECTIVE_DPI == 0
                if (SUCCEEDED(st->getDpiForMonitor(hMon, 0, &dpiX, &dpiY)) && dpiX >= 72 && dpiX <= 960) {
                    const int pct = static_cast<int>(std::lround(static_cast<double>(dpiX) * 100.0 / 96.0));
                    if (pct > st->maxDpiPercent) {
                        st->maxDpiPercent = pct;
                    }
                }
            }
            return TRUE;
        },
        reinterpret_cast<LPARAM>(&state));

    if (hShcore) {
        FreeLibrary(hShcore);
    }

    if (state.count <= 0) {
        const int sysMonitors = GetSystemMetrics(SM_CMONITORS);
        state.count = sysMonitors > 0 ? sysMonitors : 1;
    }
    if (!state.getDpiForMonitor) {
        HDC hdc = GetDC(nullptr);
        if (hdc) {
            const int logX = GetDeviceCaps(hdc, LOGPIXELSX);
            ReleaseDC(nullptr, hdc);
            if (logX >= 72 && logX <= 960) {
                state.maxDpiPercent = static_cast<int>(std::lround(static_cast<double>(logX) * 100.0 / 96.0));
            }
        }
    }

    outMonBucket = UpdateChecker::classifyMonitorCountBucket(state.count);
    outDpiBucket = UpdateChecker::classifyDpiScaleBucket(state.maxDpiPercent);
}

std::string detectRamBucket() noexcept {
    MEMORYSTATUSEX ms{};
    ms.dwLength = sizeof(ms);
    if (!GlobalMemoryStatusEx(&ms)) {
        return {};
    }
    return UpdateChecker::classifyRamBucket(ms.ullTotalPhys);
}

#pragma pack(push, 1)
struct LocalSearchDbHeader {
    uint64_t magic = 0;
    uint32_t version = 0;
    uint32_t volumeCount = 0;
    uint64_t timestamp = 0;
    uint64_t totalRecords = 0;
};
#pragma pack(pop)

// 严格只读本地 Tools3000.db 二进制头获取索引规模：严禁连接 Named Pipe 或唤醒 Tools3000_Service.exe
uint64_t readLocalIndexTotalRecordsReadOnly() {
    std::vector<std::filesystem::path> candidates;
    wchar_t appDataBuf[MAX_PATH]{};
    if (SUCCEEDED(SHGetFolderPathW(nullptr, CSIDL_APPDATA, nullptr, 0, appDataBuf)) && appDataBuf[0] != L'\0') {
        candidates.emplace_back(std::filesystem::path(appDataBuf) / L"Tools3000" / L"Tools3000.db");
    }
    const auto appDir = WinUtils::getAppDataDirectory();
    if (!appDir.empty()) {
        candidates.emplace_back(appDir / L"Tools3000.db");
    }
    wchar_t winDirBuf[MAX_PATH]{};
    const UINT winLen = GetSystemWindowsDirectoryW(winDirBuf, MAX_PATH);
    if (winLen > 0 && winLen < MAX_PATH) {
        candidates.emplace_back(
            std::filesystem::path(winDirBuf) / L"System32" / L"config" / L"systemprofile" /
            L"AppData" / L"Roaming" / L"Tools3000" / L"Tools3000.db");
    }

    uint64_t bestWriteTime = 0;
    uint64_t bestTotalRecords = 0;
    bool foundValidHeader = false;

    for (const auto& dbPath : candidates) {
        WIN32_FILE_ATTRIBUTE_DATA attr{};
        if (!GetFileAttributesExW(dbPath.c_str(), GetFileExInfoStandard, &attr)) {
            continue;
        }
        HANDLE hFile = CreateFileW(
            dbPath.c_str(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            nullptr,
            OPEN_EXISTING,
            0,
            nullptr);
        if (hFile == INVALID_HANDLE_VALUE) {
            continue;
        }
        LocalSearchDbHeader header{};
        DWORD bytesRead = 0;
        const bool ok = ReadFile(hFile, &header, sizeof(header), &bytesRead, nullptr) &&
                        bytesRead == sizeof(header);
        CloseHandle(hFile);
        if (!ok) continue;

        const bool validV3 = header.magic == 0x3330424459534145ULL && header.version == 3;
        const bool validV2 = header.magic == 0x3230424459534145ULL && header.version == 2;
        const bool validV1 = header.magic == 0x3130424459534145ULL && header.version == 1;
        if (!validV3 && !validV2 && !validV1) continue;

        ULARGE_INTEGER wt{};
        wt.LowPart = attr.ftLastWriteTime.dwLowDateTime;
        wt.HighPart = attr.ftLastWriteTime.dwHighDateTime;
        if (!foundValidHeader || wt.QuadPart > bestWriteTime) {
            foundValidHeader = true;
            bestWriteTime = wt.QuadPart;
            bestTotalRecords = header.totalRecords;
        }
    }

    if (foundValidHeader && bestTotalRecords > 0) {
        return bestTotalRecords;
    }
    return ConfigManager::instance().get<uint64_t>(SearchLastKnownTotalRecordsConfigKey, 0);
}

bool isBuiltinModuleEnabled(const ConfigManager& cfg, std::string_view code) {
    if (code == "cap") {
        return cfg.get<bool>("/plugins/capture/enabled", true);
    }
    if (code == "sch") {
        return cfg.get<bool>("/plugins/search/enabled", true);
    }
    if (code == "clp") {
        return cfg.has("/plugins/clipboard/enabled")
            ? cfg.get<bool>("/plugins/clipboard/enabled", true)
            : cfg.get<bool>("/clipboard/enabled", true);
    }
    if (code == "gst") {
        return cfg.get<bool>("/plugins/gesture/enabled", true) &&
               cfg.get<bool>("/gesture/enabled", true);
    }
    if (code == "dlg") {
        return cfg.has("/plugins/dialogenhancer/enabled")
            ? cfg.get<bool>("/plugins/dialogenhancer/enabled", true)
            : cfg.get<bool>("/dialog/enabled", true);
    }
    if (code == "kc") {
        if (cfg.has("/plugins/keycast/enabled")) return cfg.get<bool>("/plugins/keycast/enabled", true);
        if (cfg.has("/keycast/enabled")) return cfg.get<bool>("/keycast/enabled", true);
        return cfg.get<bool>("/general/keycastEnabled", true);
    }
    if (code == "sp") {
        return cfg.has("/plugins/spotlight/enabled")
            ? cfg.get<bool>("/plugins/spotlight/enabled", true)
            : cfg.get<bool>("/spotlight/enabled", true);
    }
    if (code == "te") {
        return cfg.has("/plugins/text_expander/enabled")
            ? cfg.get<bool>("/plugins/text_expander/enabled", true)
            : cfg.get<bool>("/textExpander/enabled", true);
    }
    if (code == "rb") {
        if (cfg.has("/plugins/remote_boost/enabled")) return cfg.get<bool>("/plugins/remote_boost/enabled", false);
        if (cfg.has("/plugins/remote/enabled")) return cfg.get<bool>("/plugins/remote/enabled", false);
        return cfg.get<bool>("/remote_boost/enabled", false);
    }
    if (code == "wm") {
        return cfg.has("/plugins/window_manager/enabled")
            ? cfg.get<bool>("/plugins/window_manager/enabled", false)
            : cfg.get<bool>("/windowManager/enabled", false);
    }
    if (code == "cl") {
        return cfg.has("/plugins/keyboard_remapper/enabled")
            ? cfg.get<bool>("/plugins/keyboard_remapper/enabled", false)
            : cfg.get<bool>("/keyboardRemapper/enabled", false);
    }
    if (code == "ql") {
        return cfg.has("/plugins/quick_look/enabled")
            ? cfg.get<bool>("/plugins/quick_look/enabled", false)
            : cfg.get<bool>("/quicklook/enabled", false);
    }
    if (code == "pv") {
        return cfg.has("/plugins/picasa_viewer/enabled")
            ? cfg.get<bool>("/plugins/picasa_viewer/enabled", false)
            : cfg.get<bool>("/picasa_viewer/enabled", false);
    }
    if (code == "fl") {
        return FileLocksmithEngine::isExplorerContextMenuRegistered(nullptr);
    }
    if (code == "td") {
        return cfg.has("/plugins/todo/enabled")
            ? cfg.get<bool>("/plugins/todo/enabled", true)
            : cfg.get<bool>("/todo/enabled", true);
    }
    return false;
}

struct BuiltinModuleInsightSpec {
    const char* builtinId;
    const char* shortcode;
};

// 单一事实源：内置模块 ID 与脱钩统计短码 1:1 映射表（按短码字典序；新增内置模块时同步追加此处与 Worker MODULE_CATALOG）
constexpr std::array<BuiltinModuleInsightSpec, 15> kBuiltinModuleSpecs = {{
    {"capture", "cap"},
    {"keyboard_remapper", "cl"},
    {"clipboard", "clp"},
    {"dialogenhancer", "dlg"},
    {"file_locksmith", "fl"},
    {"gesture", "gst"},
    {"keycast", "kc"},
    {"picasa_viewer", "pv"},
    {"quick_look", "ql"},
    {"remote_boost", "rb"},
    {"search", "sch"},
    {"spotlight", "sp"},
    {"todo", "td"},
    {"text_expander", "te"},
    {"window_manager", "wm"},
}};

struct WindowManagerSubmoduleInsightSpec {
    const char* featureKey;
    const char* shortcode;
};

// 单一事实源：窗口管理套件 (WindowKit) 8 大子模块开关与脱钩统计短码 1:1 映射表（catalogRev >= 2）
// 仅在窗口管理总开关 (wm) 开启时统计对应子开关，杜绝历史残留配置误报；与 WindowKitController::buildDefaultSettingsJson().features 强一致
constexpr std::array<WindowManagerSubmoduleInsightSpec, 8> kWindowManagerSubmoduleSpecs = {{
    {"altDrag", "wm_drag"},
    {"alwaysOnTop", "wm_top"},
    {"focusBorder", "wm_fb"},
    {"multiMonitor", "wm_mm"},
    {"opacity", "wm_op"},
    {"quickSwitch", "wm_qs"},
    {"snapZones", "wm_sz"},
    {"workspaces", "wm_ws"},
}};

struct FeatureUsageInsightSpec {
    const char* shortcode;
};

// 单一事实源：细粒度子功能真实月活短码白名单（c=4 8 项 + c=5 9 项，与 StatsManager 和 Worker MODULE_CATALOG 强一致）
constexpr std::array<FeatureUsageInsightSpec, 17> kFeatureUsageInsightSpecs = {{
    {"use_cap"}, {"use_cli_mcp"}, {"use_clp_trash"}, {"use_collage"}, {"use_draw"}, {"use_fm_3p"},
    {"use_hc"}, {"use_ocr"}, {"use_pin"}, {"use_pq"}, {"use_rec"}, {"use_sch_ft"},
    {"use_sch_pin"}, {"use_scroll"}, {"use_tr"}, {"use_tr_win"}, {"use_wf"},
}};

bool isWindowManagerSubmoduleEnabled(const ConfigManager& cfg, std::string_view featureKey) {
    // 总开关关闭时严格视为全部子模块未启用，避免历史开启记录在停用窗口管理后继续污染启用率
    if (!isBuiltinModuleEnabled(cfg, "wm")) {
        return false;
    }
    const std::string settingsPath = "/windowManager/settings/features/" + std::string(featureKey);
    if (cfg.has(settingsPath)) {
        return cfg.get<bool>(settingsPath, false);
    }
    const std::string flatPath = "/windowManager/features/" + std::string(featureKey);
    if (cfg.has(flatPath)) {
        return cfg.get<bool>(flatPath, false);
    }
    return false;
}

bool hasInstalledOfflineOcrModelOnDisk() noexcept {
    try {
        std::error_code ec;
        const auto ocrDir = WinUtils::getAppDataDirectory() / L"models" / L"ocr";
        if (!std::filesystem::is_directory(ocrDir, ec) || ec) {
            return false;
        }
        for (const auto& entry : std::filesystem::recursive_directory_iterator(ocrDir, ec)) {
            if (ec) break;
            if (!entry.is_regular_file(ec) || ec) continue;
            const std::wstring ext = WinUtils::toLower(entry.path().extension().wstring());
            if (ext == L".onnx") {
                return true;
            }
        }
    } catch (...) {
    }
    return false;
}

std::vector<std::string> collectEnabledBuiltinModuleCodes(const ConfigManager& cfg) {
    std::vector<std::string> out;
    out.reserve(kBuiltinModuleSpecs.size() + kWindowManagerSubmoduleSpecs.size());
    for (const auto& spec : kBuiltinModuleSpecs) {
        if (isBuiltinModuleEnabled(cfg, spec.shortcode)) {
            out.emplace_back(spec.shortcode);
        }
    }
    if (isBuiltinModuleEnabled(cfg, "wm")) {
        for (const auto& sub : kWindowManagerSubmoduleSpecs) {
            if (isWindowManagerSubmoduleEnabled(cfg, sub.featureKey)) {
                out.emplace_back(sub.shortcode);
            }
        }
    }
    std::sort(out.begin(), out.end());
    out.erase(std::unique(out.begin(), out.end()), out.end());
    return out;
}

EnvInsightSnapshot collectLocalEnvSnapshot() {
    EnvInsightSnapshot snap{};
    snap.diskTopology = detectFixedDiskTopology();
    detectMonitorAndDpiBuckets(snap.monitorBucket, snap.dpiBucket);
    snap.ramBucket = detectRamBucket();

    const std::string rawTheme = toLowerAscii(trimAscii(
        ConfigManager::instance().get<std::string>("/general/theme", "system")));
    if (rawTheme == "light" || rawTheme == "dark") {
        snap.theme = rawTheme;
    } else {
        snap.theme = "system";
    }
    snap.elevated = WinUtils::isCurrentProcessElevated();
    return snap;
}

ModInsightSnapshot collectLocalModSnapshot() {
    const auto& cfg = ConfigManager::instance();
    ModInsightSnapshot snap{};
    snap.enabledModuleCodes = collectEnabledBuiltinModuleCodes(cfg);
    // 合入当月真实触发过的细粒度子功能白名单短码与稳态布尔特性（零路径/零内容/零时间戳）
    const std::string curMonth = UpdateChecker::computeUtcCalendarBuckets(unixNow()).month;
    const auto usedFeatures = StatsManager::instance().getMonthlyUsedFeatures(curMonth);
    if (!usedFeatures.empty()) {
        snap.enabledModuleCodes.insert(
            snap.enabledModuleCodes.end(), usedFeatures.begin(), usedFeatures.end());
    }
    appendSteadyStateSlot3FeatureCodes(cfg, snap.enabledModuleCodes);
    std::sort(snap.enabledModuleCodes.begin(), snap.enabledModuleCodes.end());
    snap.enabledModuleCodes.erase(
        std::unique(snap.enabledModuleCodes.begin(), snap.enabledModuleCodes.end()),
        snap.enabledModuleCodes.end());
    snap.catalogRev = UpdateChecker::BuiltinModuleCatalogRev;
    const std::string storedOcr = UpdateChecker::normalizeOcrBackendBucket(
        cfg.get<std::string>(OcrLastActiveBackendConfigKey, "none"));
    // 若用户已卸载本地离线 OCR 模型，避免保留历史缓存导致后端统计虚高
    snap.ocrBackend = (storedOcr != "none" && !hasInstalledOfflineOcrModelOnDisk()) ? "none" : storedOcr;
    const bool searchEnabled = isBuiltinModuleEnabled(cfg, "sch");
    const uint64_t totalRecords = searchEnabled ? readLocalIndexTotalRecordsReadOnly() : 0;
    snap.indexScale = UpdateChecker::classifyIndexScaleBucket(searchEnabled, totalRecords);
    return snap;
}

bool isWhitelistedModuleShortcode(std::string_view code) noexcept {
    for (const auto& spec : kBuiltinModuleSpecs) {
        if (code == spec.shortcode) return true;
    }
    for (const auto& sub : kWindowManagerSubmoduleSpecs) {
        if (code == sub.shortcode) return true;
    }
    for (const auto& feat : kFeatureUsageInsightSpecs) {
        if (code == feat.shortcode) return true;
    }
    return false;
}

bool isProductionPingBuild() noexcept {
#ifdef _DEBUG
    return false;
#else
    return true;
#endif
}

}  // namespace

UpdateChecker& UpdateChecker::instance() {
    static UpdateChecker checker;
    return checker;
}

bool UpdateChecker::isPreReleaseVersion(std::string_view version) noexcept {
    try {
        return parseSemVerFull(version).isPreRelease;
    } catch (...) {
        return false;
    }
}

bool UpdateChecker::isNewerVersion(std::string_view candidate, std::string_view current) {
    auto left = parseSemVerFull(candidate);
    auto right = parseSemVerFull(current);
    if (left.numeric.empty() || right.numeric.empty()) return false;

    const size_t count = std::max(left.numeric.size(), right.numeric.size());
    left.numeric.resize(count, 0);
    right.numeric.resize(count, 0);
    if (left.numeric != right.numeric) {
        return left.numeric > right.numeric;
    }

    // SemVer 2.0: 相同数字段时，正式版 > 预发布版；同为预发布版按 alpha < beta < rc 及序号递增比较
    if (!left.isPreRelease && !right.isPreRelease) return false;
    if (!left.isPreRelease && right.isPreRelease) return true;
    if (left.isPreRelease && !right.isPreRelease) return false;
    if (left.preChannelRank != right.preChannelRank) {
        return left.preChannelRank > right.preChannelRank;
    }
    return left.preNumber > right.preNumber;
}

std::string UpdateChecker::selectBestReleaseJsonFromList(
    std::string_view releasesArrayJson,
    bool includePreReleases) {
    if (releasesArrayJson.empty() || releasesArrayJson.size() > MaxResponseBytes) {
        return {};
    }
    try {
        const auto list = json::parse(releasesArrayJson);
        if (!list.is_array()) return {};
        const json* best = nullptr;
        std::string bestVersion;
        for (const auto& item : list) {
            if (!item.is_object()) continue;
            if (item.value("draft", false)) continue;
            const std::string tagName = item.value("tag_name", "");
            const std::string releaseName = item.value("name", "");
            std::string ver = extractVersionString(tagName);
            if (ver.empty()) ver = extractVersionString(releaseName);
            if (ver.empty()) continue;

            const bool isPre = item.value("prerelease", false) || isPreReleaseVersion(ver);
            if (isPre && !includePreReleases) continue;

            if (!best || isNewerVersion(ver, bestVersion)) {
                best = &item;
                bestVersion = std::move(ver);
            }
        }
        return best ? best->dump() : std::string{};
    } catch (...) {
        return {};
    }
}

bool UpdateChecker::shouldCreatePreUpgradeBackup(
    std::string_view previousVersion,
    std::string_view currentVersion) noexcept {
    try {
        const auto prev = parseSemVerFull(previousVersion);
        const auto cur = parseSemVerFull(currentVersion);
        if (prev.numeric.empty() || cur.numeric.empty()) return false;
        if (prev.canonical == cur.canonical) return false;
        const int prevMajor = prev.numeric[0];
        const int curMajor = cur.numeric[0];
        const int prevMinor = prev.numeric.size() > 1 ? prev.numeric[1] : 0;
        const int curMinor = cur.numeric.size() > 1 ? cur.numeric[1] : 0;
        const bool majorOrMinorTransition = (curMajor != prevMajor) || (curMinor != prevMinor);
        return majorOrMinorTransition || cur.isPreRelease;
    } catch (...) {
        return false;
    }
}

PreUpgradeBackupResult UpdateChecker::ensurePreUpgradeSafetyBackup(
    const std::filesystem::path& dataRoot,
    std::string_view previousVersion,
    std::string_view currentVersion) {
    PreUpgradeBackupResult result{};
    if (dataRoot.empty() || !shouldCreatePreUpgradeBackup(previousVersion, currentVersion)) {
        return result;
    }

    const auto prev = parseSemVerFull(previousVersion);
    const auto cur = parseSemVerFull(currentVersion);
    result.triggered = true;

    auto sanitizeSegment = [](const std::string& raw) {
        std::string safe;
        safe.reserve(raw.size());
        for (unsigned char ch : raw) {
            if (std::isalnum(ch) || ch == '.' || ch == '-' || ch == '_') {
                safe.push_back(static_cast<char>(ch));
            } else {
                safe.push_back('_');
            }
        }
        return safe;
    };

    const std::string folderName =
        "pre-upgrade-v" + sanitizeSegment(prev.canonical) + "-to-v" + sanitizeSegment(cur.canonical);
    result.backupDir = dataRoot / L"backups" / WinUtils::utf8ToWstring(folderName);

    std::error_code ec;
    const auto metaPath = result.backupDir / L"backup_meta.json";
    if (std::filesystem::exists(metaPath, ec)) {
        return result;
    }

    try {
        std::filesystem::create_directories(result.backupDir, ec);
        if (ec) {
            LOG_WARN("UpdateChecker: failed to create pre-upgrade backup dir: {}", ec.message());
            return result;
        }

        const std::array<std::filesystem::path, 5> candidates = {
            std::filesystem::path(L"config.json"),
            std::filesystem::path(L"clipboard") / L"clipboard.db",
            std::filesystem::path(L"clipboard") / L"history.bin",
            std::filesystem::path(L"clipboard") / L"index.json",
            std::filesystem::path(L"todo") / L"todo.db",
        };

        json copiedList = json::array();
        for (const auto& rel : candidates) {
            const auto src = dataRoot / rel;
            std::error_code fileEc;
            if (!std::filesystem::is_regular_file(src, fileEc)) continue;
            const uint64_t sz = std::filesystem::file_size(src, fileEc);
            if (fileEc || sz == 0 || sz > MaxPreUpgradeBackupSingleFileBytes) continue;

            const auto dst = result.backupDir / rel;
            if (dst.has_parent_path()) {
                std::filesystem::create_directories(dst.parent_path(), fileEc);
            }
            if (std::filesystem::copy_file(src, dst, std::filesystem::copy_options::overwrite_existing, fileEc) &&
                !fileEc) {
                ++result.copiedFiles;
                copiedList.push_back(WinUtils::wstringToUtf8(rel.generic_wstring()));
            }
        }

        if (result.copiedFiles == 0) {
            std::filesystem::remove_all(result.backupDir, ec);
            return result;
        }

        const json meta = {
            {"schemaVersion", 1},
            {"previousVersion", prev.canonical},
            {"currentVersion", cur.canonical},
            {"createdUnix", unixNow()},
            {"files", copiedList},
        };
        const auto tmpMetaPath = result.backupDir / L"backup_meta.json.tmp";
        {
            std::ofstream ofs(tmpMetaPath, std::ios::binary | std::ios::trunc);
            if (!ofs) return result;
            const std::string dump = meta.dump(2) + "\n";
            ofs.write(dump.data(), static_cast<std::streamsize>(dump.size()));
            ofs.flush();
            if (!ofs.good()) return result;
        }
        std::filesystem::rename(tmpMetaPath, metaPath, ec);
        if (ec) {
            std::filesystem::copy_file(tmpMetaPath, metaPath, std::filesystem::copy_options::overwrite_existing, ec);
            std::filesystem::remove(tmpMetaPath, ec);
        }
        result.created = !ec;
        if (result.created) {
            LOG_INFO("UpdateChecker: created pre-upgrade safety backup ({} files) from v{} to v{}",
                     result.copiedFiles, prev.canonical, cur.canonical);
        }
    } catch (const std::exception& e) {
        LOG_WARN("UpdateChecker: pre-upgrade safety backup failed: {}", e.what());
    }
    return result;
}

bool UpdateChecker::isTrustedMirrorDownloadUrl(std::string_view url) noexcept {
    try {
        const std::string trimmed = trimAscii(url);
        const std::string low = toLowerAscii(trimmed);
        const std::string_view prefix(MirrorReleasesPrefix);
        if (low.rfind(prefix, 0) != 0) {
            return false;
        }
        const std::string_view rest = std::string_view(trimmed).substr(prefix.size());
        if (rest.empty()) {
            return false;
        }
        // 严格要求路径形态为 releases/<tag>/<assetName>，仅允许两段路径，杜绝路径穿越与开放重定向
        const size_t slash = rest.find('/');
        if (slash == std::string_view::npos || rest.find('/', slash + 1) != std::string_view::npos) {
            return false;
        }
        const std::string_view tagPart = rest.substr(0, slash);
        const std::string_view assetPart = rest.substr(slash + 1);
        if (!isSafeMirrorPathSegment(tagPart) || !isSafeMirrorPathSegment(assetPart)) {
            return false;
        }
        if (!isSafeAssetFileName(assetPart)) {
            return false;
        }
        return !parseSemVerFull(tagPart).numeric.empty();
    } catch (...) {
        return false;
    }
}

bool UpdateChecker::isTrustedReleaseDownloadUrl(std::string_view url) noexcept {
    return isOfficialGitHubDownloadUrl(url) || isTrustedMirrorDownloadUrl(url);
}

std::string UpdateChecker::buildCandidateMirrorDownloadUrl(
    std::string_view releaseTag,
    std::string_view assetName) {
    const std::string cleanTag = trimAscii(releaseTag);
    const std::string cleanAsset = trimAscii(assetName);
    if (cleanTag.empty() || !isSafeMirrorPathSegment(cleanTag) || !isSafeAssetFileName(cleanAsset)) {
        return {};
    }
    const auto parsedVer = parseSemVerFull(cleanTag);
    if (parsedVer.numeric.empty()) {
        return {};
    }
    const std::string normalizedTag = (cleanTag[0] == 'v' || cleanTag[0] == 'V')
        ? ("v" + cleanTag.substr(1))
        : ("v" + cleanTag);
    const std::string candidate = std::string(MirrorReleasesPrefix) + normalizedTag + "/" + cleanAsset;
    return isTrustedMirrorDownloadUrl(candidate) ? candidate : std::string{};
}

std::vector<DownloadCandidate> UpdateChecker::rankDownloadCandidates(
    std::string_view officialUrl,
    std::string_view mirrorUrl,
    bool mirrorEnabled,
    const std::vector<DownloadSourceProbe>& probes) {
    std::vector<DownloadCandidate> ranked;
    const std::string cleanOfficial = trimAscii(officialUrl);
    const std::string cleanMirror = trimAscii(mirrorUrl);

    const bool hasOfficial = isOfficialGitHubDownloadUrl(cleanOfficial);
    const bool hasMirror = mirrorEnabled &&
                           isTrustedMirrorDownloadUrl(cleanMirror) &&
                           cleanMirror != cleanOfficial;

    if (!hasOfficial && !hasMirror) {
        return ranked;
    }
    if (!hasMirror) {
        ranked.push_back(DownloadCandidate{cleanOfficial, false});
        return ranked;
    }
    if (!hasOfficial) {
        ranked.push_back(DownloadCandidate{cleanMirror, true});
        return ranked;
    }

    const DownloadSourceProbe* officialProbe = nullptr;
    const DownloadSourceProbe* mirrorProbe = nullptr;
    for (const auto& p : probes) {
        if (p.url == cleanMirror) {
            mirrorProbe = &p;
        } else if (p.url == cleanOfficial) {
            officialProbe = &p;
        }
    }

    auto isUsableProbe = [](const DownloadSourceProbe* p) -> bool {
        if (!p || !p->ok || (p->statusCode != 200 && p->statusCode != 206)) return false;
        if (p->contentLength > MaxInstallerBytes) return false;
        if (p->contentLength > 0 && p->contentLength < MinPlausibleReleaseProbeBytes) return false;
        return true;
    };

    const bool mirrorOk = isUsableProbe(mirrorProbe);
    const bool officialOk = isUsableProbe(officialProbe);

    bool preferMirrorFirst = true;
    if (mirrorOk && officialOk) {
        preferMirrorFirst = mirrorProbe->bytesPerSecond != officialProbe->bytesPerSecond
            ? mirrorProbe->bytesPerSecond > officialProbe->bytesPerSecond
            : mirrorProbe->latencyMs <= officialProbe->latencyMs;
    } else if (officialOk && !mirrorOk) {
        preferMirrorFirst = false;
    } else if (!mirrorOk && mirrorProbe != nullptr) {
        // 镜像探测明确失败或返回非 200（如尚未同步完成 404），优先走官方源，同时仍保留镜像作最后备选或直接官方保底
        preferMirrorFirst = false;
    }

    if (preferMirrorFirst) {
        ranked.push_back(DownloadCandidate{cleanMirror, true});
        ranked.push_back(DownloadCandidate{cleanOfficial, false});
    } else {
        ranked.push_back(DownloadCandidate{cleanOfficial, false});
        // 仅当镜像探测未返回明确 404/403 永久拒绝时保留镜像作为次选
        if (!mirrorProbe || (mirrorProbe->statusCode != 404 && mirrorProbe->statusCode != 403)) {
            ranked.push_back(DownloadCandidate{cleanMirror, true});
        }
    }
    return ranked;
}

// 资产 SHA-256 哈希、SHA256SUMS.txt 解析与单调信任验签策略已拆分至 UpdateAssetVerification.cpp

std::string UpdateChecker::parseReleaseTagFromRedirectLocation(std::string_view location) {
    std::string cleaned = trimAscii(location);
    if (cleaned.empty()) return {};

    const size_t cutPos = cleaned.find_first_of("?#");
    if (cutPos != std::string::npos) {
        cleaned.erase(cutPos);
    }
    while (!cleaned.empty() && cleaned.back() == '/') {
        cleaned.pop_back();
    }
    if (cleaned.empty()) return {};

    const std::string low = toLowerAscii(cleaned);
    constexpr std::string_view kFullPrefix =
        "https://github.com/yuan278501381/tools3000/releases/tag/";
    constexpr std::string_view kRelPrefix =
        "/yuan278501381/tools3000/releases/tag/";

    size_t tagStart = std::string::npos;
    if (low.rfind(kFullPrefix, 0) == 0) {
        tagStart = kFullPrefix.size();
    } else if (low.rfind(kRelPrefix, 0) == 0) {
        tagStart = kRelPrefix.size();
    } else {
        return {};
    }

    const std::string_view tagSegment = std::string_view(cleaned).substr(tagStart);
    if (tagSegment.empty() ||
        tagSegment.find('/') != std::string_view::npos ||
        tagSegment.find('\\') != std::string_view::npos) {
        return {};
    }
    return parseStrictSemVerString(tagSegment);
}

std::string UpdateChecker::parseLatestVersionFromScoopManifest(std::string_view manifestJson) {
    if (manifestJson.empty() || manifestJson.size() > MaxScoopManifestBytes) {
        return {};
    }
    if (manifestJson.size() >= 3 &&
        static_cast<unsigned char>(manifestJson[0]) == 0xEF &&
        static_cast<unsigned char>(manifestJson[1]) == 0xBB &&
        static_cast<unsigned char>(manifestJson[2]) == 0xBF) {
        manifestJson.remove_prefix(3);
    }
    const json parsed = json::parse(manifestJson.begin(), manifestJson.end(), nullptr, false);
    if (parsed.is_discarded() || !parsed.is_object()) {
        return {};
    }
    const auto it = parsed.find("version");
    if (it == parsed.end() || !it->is_string()) {
        return {};
    }
    return parseStrictSemVerString(it->get<std::string>());
}

std::string UpdateChecker::buildStandardReleaseAssetName(
    std::string_view version,
    bool portableMode,
    bool arm64) {
    const std::string cleanVer = parseStrictSemVerString(version);
    if (cleanVer.empty()) return {};

    std::string name;
    if (portableMode) {
        name = arm64
            ? ("Tools3000-v" + cleanVer + "-win-arm64-portable.zip")
            : ("Tools3000-v" + cleanVer + "-win-x64-portable.zip");
    } else {
        name = arm64
            ? ("Tools3000-v" + cleanVer + "-Setup-arm64.exe")
            : ("Tools3000-v" + cleanVer + "-Setup.exe");
    }
    return isSafeAssetFileName(name) ? name : std::string{};
}

std::string UpdateChecker::getStateJsonString() const {
    std::lock_guard lock(m_stateMutex);
    const auto& s = m_state;
    const bool readyToInstall = (s.status == "readyToInstall" && !s.downloadedFilePath.empty());
    const std::string dismissedVersion = readDismissedVersion();
    const bool dismissed = s.hasUpdate && isSameVersionTag(s.latestVersion, dismissedVersion);
    const bool badgeVisible = s.hasUpdate && !dismissed;
    const json payload = {
        {"status", s.status},
        {"hasUpdate", s.hasUpdate},
        {"badgeVisible", badgeVisible},
        {"dismissed", dismissed},
        {"dismissedVersion", dismissedVersion},
        {"isPortable", s.isPortable},
        {"currentVersion", s.currentVersion},
        {"latestVersion", s.latestVersion},
        {"releaseUrl", s.releaseUrl},
        {"releaseNotes", s.releaseNotes},
        {"assetName", s.assetName},
        {"assetSize", s.assetSize},
        {"downloadedBytes", s.downloadedBytes},
        {"progress", s.progress},
        {"readyToInstall", readyToInstall},
        {"autoDownloadUpdates", ConfigManager::instance().get<bool>("/general/autoDownloadUpdates", true)},
        {"receiveBetaUpdates", ConfigManager::instance().get<bool>(ReceiveBetaUpdatesConfigKey, false)},
        {"isPreRelease", isPreReleaseVersion(s.latestVersion)},
        {"currentIsPreRelease", isPreReleaseVersion(s.currentVersion)},
        {"error", s.error},
        {"verificationDetail", s.verificationDetail},
        {"manualUpgradeRecommended", s.manualUpgradeRecommended},
        {"blockedLatestVersion", s.blockedLatestVersion},
        {"blockedLatestReleaseUrl", s.blockedLatestReleaseUrl}
    };
    return payload.dump(-1, ' ', false, json::error_handler_t::replace);
}

void UpdateChecker::broadcastStateLocked(bool emitLegacyResult, bool emitToast) {
    const auto& s = m_state;
    const bool readyToInstall = (s.status == "readyToInstall" && !s.downloadedFilePath.empty());
    const std::string dismissedVersion = readDismissedVersion();
    const bool dismissed = s.hasUpdate && isSameVersionTag(s.latestVersion, dismissedVersion);
    const bool badgeVisible = s.hasUpdate && !dismissed;
    const json statePayload = {
        {"status", s.status},
        {"hasUpdate", s.hasUpdate},
        {"badgeVisible", badgeVisible},
        {"dismissed", dismissed},
        {"dismissedVersion", dismissedVersion},
        {"isPortable", s.isPortable},
        {"currentVersion", s.currentVersion},
        {"latestVersion", s.latestVersion},
        {"releaseUrl", s.releaseUrl},
        {"releaseNotes", s.releaseNotes},
        {"assetName", s.assetName},
        {"assetSize", s.assetSize},
        {"downloadedBytes", s.downloadedBytes},
        {"progress", s.progress},
        {"readyToInstall", readyToInstall},
        {"autoDownloadUpdates", ConfigManager::instance().get<bool>("/general/autoDownloadUpdates", true)},
        {"receiveBetaUpdates", ConfigManager::instance().get<bool>(ReceiveBetaUpdatesConfigKey, false)},
        {"isPreRelease", isPreReleaseVersion(s.latestVersion)},
        {"currentIsPreRelease", isPreReleaseVersion(s.currentVersion)},
        {"error", s.error},
        {"verificationDetail", s.verificationDetail},
        {"manualUpgradeRecommended", s.manualUpgradeRecommended},
        {"blockedLatestVersion", s.blockedLatestVersion},
        {"blockedLatestReleaseUrl", s.blockedLatestReleaseUrl}
    };
    MessageBridge::instance().pushEvent("update.state", statePayload);
    if (emitLegacyResult) {
        json legacy = statePayload;
        if (readyToInstall || s.status == "downloading") {
            legacy["status"] = "available";
        }
        MessageBridge::instance().pushEvent("update.result", legacy);
    }
    EventBus::instance().publish(UpdateStatusChangedEvent{
        s.hasUpdate,
        readyToInstall,
        s.latestVersion,
        badgeVisible
    });
    if (emitToast && badgeVisible) {
        const bool isZh = WinUtils::isSystemLanguageChinese();
        std::wstring message;
        if (readyToInstall) {
            message = isZh
                ? L"Tools3000 " + WinUtils::utf8ToWstring(s.latestVersion) + L" 更新已下载就绪，可一键安装"
                : L"Tools3000 " + WinUtils::utf8ToWstring(s.latestVersion) + L" update downloaded and ready to install";
        } else {
            message = isZh
                ? L"Tools3000 有新版本可用: " + WinUtils::utf8ToWstring(s.latestVersion)
                : L"A new Tools3000 version is available: " + WinUtils::utf8ToWstring(s.latestVersion);
        }
        EventBus::instance().publish(ShowToastEvent{message});
    }
}

bool UpdateChecker::dismissCurrentUpdate() {
    std::lock_guard stLock(m_stateMutex);
    if (!m_state.hasUpdate || m_state.latestVersion.empty()) {
        return false;
    }
    const std::string normalized = normalizeVersionTag(m_state.latestVersion);
    if (normalized.empty()) {
        return false;
    }
    writeDismissedVersion(normalized);
    LOG_INFO("UpdateChecker: dismissed update badge for {}", normalized);
    broadcastStateLocked(/*emitLegacyResult=*/false, /*emitToast=*/false);
    return true;
}

void UpdateChecker::clearDismissedVersion() {
    std::lock_guard stLock(m_stateMutex);
    const std::string existing = readDismissedVersion();
    if (existing.empty()) {
        return;
    }
    writeDismissedVersion("");
    LOG_INFO("UpdateChecker: cleared dismissed update version (previous={})", existing);
    if (m_state.hasUpdate) {
        broadcastStateLocked(/*emitLegacyResult=*/false, /*emitToast=*/false);
    }
}

bool UpdateChecker::isAutomatedTestEnvironment() noexcept {
    static constexpr std::array<const wchar_t*, 8> kTestEnvVars = {
        L"TOOLS3000_TEST_MODE",
        L"TOOLS3000_E2E",
        L"TOOLS3000_DISABLE_UPDATE_CHECK",
        L"TOOLS3000_ALLOW_INJECTED_KEYBOARD",
        L"TOOLS3000_ALLOW_INJECTED_MOUSE",
        L"TOOLS3000_TEST_ONLY_DRIVE",
        L"CI",
        L"GITHUB_ACTIONS",
    };
    for (const wchar_t* varName : kTestEnvVars) {
        if (isTruthyEnvVar(varName)) {
            return true;
        }
    }
    return isSandboxTestDataRoot();
}

int64_t UpdateChecker::computeDownloadRetryDelaySeconds(int consecutiveFailures) noexcept {
    if (consecutiveFailures <= 1) return 60;       // 1 min
    if (consecutiveFailures == 2) return 5 * 60;   // 5 min
    if (consecutiveFailures == 3) return 15 * 60;  // 15 min
    return 30 * 60;                                // 30 min cap
}

bool UpdateChecker::shouldRetryAutoDownload(
    bool autoDownloadEnabled,
    std::string_view status,
    bool hasUpdate,
    bool dismissed,
    int consecutiveFailures,
    int64_t nowUnix,
    int64_t nextRetryUnix,
    bool ignoreBackoff) noexcept {
    if (!autoDownloadEnabled || !hasUpdate || dismissed) {
        return false;
    }
    if (status != "available") {
        return false;
    }
    if (consecutiveFailures >= MaxAutoDownloadRetries) {
        return false;
    }
    if (!ignoreBackoff && nextRetryUnix > 0 && nowUnix < nextRetryUnix) {
        return false;
    }
    return true;
}

bool UpdateChecker::parseContentRangeHeader(
    std::string_view headerValue,
    uint64_t& outStart,
    uint64_t& outEnd,
    uint64_t& outTotal) noexcept {
    outStart = 0;
    outEnd = 0;
    outTotal = 0;
    const std::string s = trimAscii(headerValue);
    // Expected: "bytes <start>-<end>/<total>" (total may be numeric; reject "*" for strict size integrity)
    if (s.size() < 9) return false;
    std::string prefix = toLowerAscii(std::string_view(s).substr(0, 6));
    if (prefix != "bytes ") return false;
    const size_t dash = s.find('-', 6);
    const size_t slash = (dash != std::string::npos) ? s.find('/', dash + 1) : std::string::npos;
    if (dash == std::string::npos || slash == std::string::npos) return false;
    auto parseU64 = [](std::string_view part, uint64_t& dst) -> bool {
        if (part.empty()) return false;
        uint64_t val = 0;
        for (char ch : part) {
            if (!std::isdigit(static_cast<unsigned char>(ch))) return false;
            const uint64_t digit = static_cast<uint64_t>(ch - '0');
            if (val > (std::numeric_limits<uint64_t>::max() - digit) / 10ULL) return false;
            val = val * 10ULL + digit;
        }
        dst = val;
        return true;
    };
    const std::string_view sv(s);
    if (!parseU64(sv.substr(6, dash - 6), outStart)) return false;
    if (!parseU64(sv.substr(dash + 1, slash - dash - 1), outEnd)) return false;
    if (!parseU64(sv.substr(slash + 1), outTotal)) return false;
    return outStart <= outEnd && outEnd < outTotal;
}

bool UpdateChecker::shouldRunAutomaticCheck(
    int64_t nowUnix,
    int64_t lastAttemptUnix,
    int64_t lastSuccessUnix,
    std::string_view currentVersion,
    std::string_view lastAttemptVersion) noexcept {
    // 版本跃迁（例如刚装完新/旧离线包首次启动）：不沿用旧版遗留的 4 小时冷却，确保紧急热修快速触达
    if (!currentVersion.empty() && !lastAttemptVersion.empty() &&
        !isSameVersionTag(currentVersion, lastAttemptVersion)) {
        return true;
    }
    if (lastAttemptUnix <= 0 || nowUnix < lastAttemptUnix) {
        return true;
    }
    const bool lastSucceeded = (lastSuccessUnix >= lastAttemptUnix);
    const int64_t cooldownSeconds = lastSucceeded
        ? AutomaticSuccessIntervalSeconds
        : AutomaticFailureRetrySeconds;
    return (nowUnix - lastAttemptUnix) >= cooldownSeconds;
}

bool UpdateChecker::shouldPreserveStagedReadyPackage(
    std::string_view stagedStatus,
    std::string_view stagedVersion,
    std::string_view stagedFilePath,
    std::string_view incomingStatus,
    std::string_view incomingVersion,
    bool incomingHasUpdate) {
    if (stagedStatus != "readyToInstall" || stagedVersion.empty() || stagedFilePath.empty()) {
        return false;
    }
    // 后台续检遇断网/接口异常：原样保留已验真的本地就绪包，绝不闪红报错
    if (incomingStatus == "error" || incomingStatus == "unavailable") {
        return true;
    }
    // 远端最新仍是同一版本（或更旧）：保留本地已就绪包
    if (incomingHasUpdate && !isNewerVersion(incomingVersion, stagedVersion)) {
        return true;
    }
    return false;
}

bool UpdateChecker::checkAsync(bool force) {
    if (m_stopping.load()) return false;
    if (!force && isAutomatedTestEnvironment()) {
        LOG_DEBUG("UpdateChecker: skipping automatic update check in automated test/CI environment");
        return false;
    }
    auto& config = ConfigManager::instance();
    if (!force && !config.get<bool>("/general/checkUpdates", true)) return false;

    if (force) {
        clearDismissedVersion();
    }

    const int64_t now = unixNow();
    if (!force) {
        {
            std::lock_guard stLock(m_stateMutex);
            // 仅下载进行中跳过；readyToInstall 允许按 4 小时周期继续后台轻查，防止连续发版时永久卡在旧缓存包
            if (m_state.status == "downloading") {
                return false;
            }
        }
        const int64_t lastAttempt = config.get<int64_t>("/update/lastAttemptUnix", 0);
        const int64_t lastSuccess = config.get<int64_t>("/update/lastSuccessUnix", 0);
        const std::string lastAttemptVer = config.get<std::string>("/update/lastAttemptVersion", "");
        if (!shouldRunAutomaticCheck(now, lastAttempt, lastSuccess, currentVersion(), lastAttemptVer)) {
            return false;
        }
    }

    std::lock_guard lock(m_workerMutex);
    if (m_stopping.load() || m_busy.exchange(true)) return false;
    if (m_worker.joinable()) m_worker.join();
    config.set("/update/lastAttemptUnix", now);
    config.set("/update/lastAttemptVersion", currentVersion());
    const bool autoDl = config.get<bool>("/general/autoDownloadUpdates", true);
    {
        std::lock_guard stLock(m_stateMutex);
        if (m_state.status != "downloading" && m_state.status != "readyToInstall") {
            m_state.status = "checking";
            m_state.error.clear();
        }
    }
    m_worker = std::jthread([this, autoDl, force](std::stop_token stopToken) {
        workerMain(stopToken, autoDl, force);
    });
    return true;
}

bool UpdateChecker::downloadUpdateAsync() {
    return startDownloadInternal(/*isAutoTriggered=*/false, /*shadowSupersede=*/false);
}

bool UpdateChecker::startDownloadInternal(bool isAutoTriggered, bool shadowSupersede) {
    if (m_stopping.load()) return false;
    std::string downloadUrl;
    std::string assetName;
    {
        std::lock_guard stLock(m_stateMutex);
        const UpdateStateSnapshot* src = (shadowSupersede && m_shadowPendingRelease.has_value())
            ? &(*m_shadowPendingRelease)
            : &m_state;
        if (!src->hasUpdate || src->downloadUrl.empty() || src->assetName.empty()) {
            return false;
        }
        if (!isAutoTriggered) {
            m_autoDownloadFailures = 0;
            m_nextAutoDownloadRetryUnix = 0;
            m_terminalFailVersion.clear();
            m_terminalFailSha256.clear();
            m_terminalFailError.clear();
            m_terminalFailDetail.clear();
            if (!readDismissedVersion().empty()) {
                writeDismissedVersion("");
                LOG_INFO("UpdateChecker: cleared dismissed version on explicit download request");
            }
        } else if (!m_terminalFailVersion.empty() &&
                   isSameVersionTag(src->latestVersion, m_terminalFailVersion)) {
            LOG_INFO("UpdateChecker: skipping auto-download for terminal verification failure (version={}, detail={})",
                     src->latestVersion, m_terminalFailDetail);
            return false;
        }
        if (!shadowSupersede && m_state.status == "readyToInstall" && !m_state.downloadedFilePath.empty()) {
            std::error_code ec;
            if (std::filesystem::exists(WinUtils::utf8ToWstring(m_state.downloadedFilePath), ec)) {
                broadcastStateLocked(false, false);
                return true;
            }
        }
        downloadUrl = src->downloadUrl;
        assetName = src->assetName;
    }
    if (!isTrustedReleaseDownloadUrl(downloadUrl) || !isSafeAssetFileName(assetName)) {
        return false;
    }

    std::lock_guard lock(m_workerMutex);
    if (m_stopping.load() || m_downloading.exchange(true)) return false;
    if (m_downloadWorker.joinable()) m_downloadWorker.join();
    m_downloadWorker = std::jthread([this, isAutoTriggered, shadowSupersede](std::stop_token stopToken) {
        downloadWorkerMain(stopToken, isAutoTriggered, shadowSupersede);
    });
    return true;
}

void UpdateChecker::setScheduleRetryCallback(std::function<void(uint32_t delayMs)> callback) {
    std::lock_guard stLock(m_stateMutex);
    m_scheduleRetryCallback = std::move(callback);
}

void UpdateChecker::onPeriodicTick(bool isSystemResume) {
    if (m_stopping.load() || isAutomatedTestEnvironment()) return;
    auto& cfg = ConfigManager::instance();
    const bool checkEnabled = cfg.get<bool>("/general/checkUpdates", true);
    const bool autoDl = cfg.get<bool>("/general/autoDownloadUpdates", true);

    bool triggerPendingDownload = false;
    bool triggerShadowDownload = false;
    if (checkEnabled && autoDl && !m_downloading.load() && !m_busy.load()) {
        std::lock_guard stLock(m_stateMutex);
        if (m_state.status == "readyToInstall" && m_shadowPendingRelease.has_value()) {
            const auto& cand = *m_shadowPendingRelease;
            const bool candTerminalBlocked =
                !m_terminalFailVersion.empty() && isSameVersionTag(cand.latestVersion, m_terminalFailVersion);
            const bool candDismissed =
                cand.hasUpdate && isSameVersionTag(cand.latestVersion, readDismissedVersion());
            if (!candTerminalBlocked && isSystemResume && m_autoDownloadFailures >= MaxAutoDownloadRetries &&
                cand.hasUpdate && !candDismissed) {
                m_autoDownloadFailures = MaxAutoDownloadRetries - 1;
                m_nextAutoDownloadRetryUnix = 0;
            }
            triggerShadowDownload = !candTerminalBlocked && shouldRetryAutoDownload(
                autoDl, "available", cand.hasUpdate, candDismissed,
                m_autoDownloadFailures, unixNow(), m_nextAutoDownloadRetryUnix,
                /*ignoreBackoff=*/isSystemResume);
        } else {
            const bool terminalBlocked =
                !m_terminalFailVersion.empty() && isSameVersionTag(m_state.latestVersion, m_terminalFailVersion);
            const bool isDismissed =
                m_state.hasUpdate && isSameVersionTag(m_state.latestVersion, readDismissedVersion());
            if (!terminalBlocked && isSystemResume && m_autoDownloadFailures >= MaxAutoDownloadRetries &&
                m_state.hasUpdate && m_state.status == "available" && !isDismissed) {
                // Wake from sleep/unlock grants one fresh recovery attempt
                m_autoDownloadFailures = MaxAutoDownloadRetries - 1;
                m_nextAutoDownloadRetryUnix = 0;
            }
            triggerPendingDownload = !terminalBlocked && shouldRetryAutoDownload(
                autoDl, m_state.status, m_state.hasUpdate, isDismissed,
                m_autoDownloadFailures, unixNow(), m_nextAutoDownloadRetryUnix,
                /*ignoreBackoff=*/isSystemResume);
        }
    }

    if (triggerShadowDownload) {
        LOG_INFO("UpdateChecker: retrying pending shadow supersede download (resume={})", isSystemResume);
        if (startDownloadInternal(/*isAutoTriggered=*/true, /*shadowSupersede=*/true)) {
            return;
        }
    }

    if (triggerPendingDownload) {
        LOG_INFO("UpdateChecker: retrying pending auto-download (resume={})", isSystemResume);
        if (startDownloadInternal(/*isAutoTriggered=*/true, /*shadowSupersede=*/false)) {
            return;
        }
    }

    checkAsync(/*force=*/false);
}

void UpdateChecker::onSettingsChanged(bool checkUpdatesEnabled, bool autoDownloadEnabled) {
    if (m_stopping.load() || isAutomatedTestEnvironment()) return;
    if (!checkUpdatesEnabled) return;

    bool triggerImmediateDownload = false;
    bool needCheckNow = false;
    {
        std::lock_guard stLock(m_stateMutex);
        const bool isDismissed =
            m_state.hasUpdate && isSameVersionTag(m_state.latestVersion, readDismissedVersion());
        if (autoDownloadEnabled && m_state.hasUpdate && !isDismissed &&
            m_state.status == "available" && !m_state.downloadUrl.empty() &&
            !( !m_terminalFailVersion.empty() && isSameVersionTag(m_state.latestVersion, m_terminalFailVersion) )) {
            m_autoDownloadFailures = 0;
            m_nextAutoDownloadRetryUnix = 0;
            triggerImmediateDownload = true;
        } else if (m_state.status == "idle" || m_state.status == "error") {
            needCheckNow = true;
        }
    }

    if (triggerImmediateDownload) {
        LOG_INFO("UpdateChecker: autoDownloadUpdates enabled with update available, starting download immediately");
        (void)startDownloadInternal(/*isAutoTriggered=*/true);
        return;
    }

    if (needCheckNow) {
        // Respect cooldown unless never checked or last attempt failed
        if (!checkAsync(/*force=*/false)) {
            // Even inside cooldown, if state is still idle (e.g. user toggled checkUpdates ON after startup skipped it), run once
            bool stillIdle = false;
            {
                std::lock_guard stLock(m_stateMutex);
                stillIdle = (m_state.status == "idle");
            }
            if (stillIdle) {
                (void)checkAsync(/*force=*/true);
            }
        }
    }
}

bool UpdateChecker::isInnoInstalledDirectory(const std::filesystem::path& exeDir) noexcept {
    try {
        if (exeDir.empty()) return false;
        std::error_code ec;
        if (std::filesystem::exists(exeDir / L"unins000.exe", ec) ||
            std::filesystem::exists(exeDir / L"unins000.dat", ec)) {
            return true;
        }
        if (hasInnoInstallerMarkerInRegistry(exeDir)) {
            return true;
        }
    } catch (...) {
    }
    return false;
}

bool UpdateChecker::canWriteToDirectory(const std::filesystem::path& dir) noexcept {
    try {
        if (dir.empty()) return false;
        std::error_code ec;
        if (!std::filesystem::is_directory(dir, ec)) return false;
        const std::wstring probeName =
            L".t3k_write_probe_" + std::to_wstring(GetCurrentProcessId()) + L"_" +
            std::to_wstring(GetTickCount64()) + L".tmp";
        const std::filesystem::path probePath = dir / probeName;
        HANDLE hFile = CreateFileW(
            probePath.c_str(),
            GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            nullptr,
            CREATE_NEW,
            FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_TEMPORARY | FILE_FLAG_DELETE_ON_CLOSE,
            nullptr);
        if (hFile == INVALID_HANDLE_VALUE) {
            return false;
        }
        CloseHandle(hFile);
        return true;
    } catch (...) {
    }
    return false;
}

bool UpdateChecker::isPortableDirectory(const std::filesystem::path& exeDir) noexcept {
    try {
        if (exeDir.empty()) return false;
        std::error_code ec;

        // 1. 最高优先级正交解耦：Inno Setup 正式安装目录必然包含 unins000.exe/unins000.dat
        //    或在卸载注册表中精确匹配 InstallLocation。即使安装目录内新建了 .tools3000 / data
        //    作为本地便携数据目录，在线更新通道仍必须坚定走 Setup.exe（提权安装 + SCM 停服 +
        //    [InstallDelete] 清理旧文件，同时天然保留 .tools3000 用户数据），彻底根绝砖机风险！
        if (isInnoInstalledDirectory(exeDir)) {
            return false;
        }

        // 2. 显式便携标记或便携数据目录（非 Inno 安装目录）
        if (std::filesystem::exists(exeDir / L"portable.flag", ec)) return true;
        if (std::filesystem::is_directory(exeDir / L".tools3000", ec)) return true;
        if (std::filesystem::is_directory(exeDir / L"data", ec)) return true;
        if (std::filesystem::is_directory(exeDir / L"portable_data", ec)) return true;

        // 3. 既非 Inno Setup 安装目录也无卸载器：判定为绿色解压便携版，杜绝自动更新误走 Setup.exe 安装出重复副本
        return true;
    } catch (...) {
    }
    return false;
}

std::wstring UpdateChecker::buildInstallerParameters() {
    // 严禁传 /CLOSEAPPLICATIONS（会覆盖 installer.iss 的 CloseApplications=no 并唤醒 Windows Restart Manager，
    // 在旧进程退场空窗期抢先弹出“无法自动关闭所有应用程序”错误框）；
    // 进程优雅等待、僵尸清场与升级后自动拉起均由 installer.iss (/AUTOUPDATE) 统一毫秒级精准接管。
    return L"/SILENT /NOCLOSEAPPLICATIONS /NORESTARTAPPLICATIONS /AUTOUPDATE";
}

std::wstring UpdateChecker::buildInstallerParametersForDir(const std::filesystem::path& installDir) {
    std::wstring params = buildInstallerParameters();
    if (installDir.empty()) return params;
    std::wstring dirW = installDir.wstring();
    while (dirW.size() > 3 && (dirW.back() == L'\\' || dirW.back() == L'/')) {
        dirW.pop_back();
    }
    if (dirW.empty()) return params;
    std::wstring sanitized;
    sanitized.reserve(dirW.size());
    for (wchar_t ch : dirW) {
        if (ch != L'"' && ch != L'\r' && ch != L'\n') {
            sanitized.push_back(ch);
        }
    }
    if (!sanitized.empty()) {
        params += L" /DIR=\"" + sanitized + L"\"";
    }
    return params;
}

std::wstring UpdateChecker::buildPortableUpdaterScript(
    const std::filesystem::path& zipPath,
    const std::filesystem::path& targetDir,
    const std::filesystem::path& logFilePath,
    uint32_t parentPid,
    bool relaunchAfterUpdate) {
    const std::wstring zipEsc = escapePowerShellSingleQuoted(zipPath.wstring());
    const std::wstring targetEsc = escapePowerShellSingleQuoted(targetDir.wstring());
    const std::wstring logEsc = escapePowerShellSingleQuoted(logFilePath.wstring());
    const std::wstring relaunchLit = relaunchAfterUpdate ? L"$true" : L"$false";

    std::wstring script;
    script.reserve(9216);
    script += L"$ErrorActionPreference = 'Stop'\r\n";
    script += L"$zipPath = '" + zipEsc + L"'\r\n";
    script += L"$targetDir = '" + targetEsc + L"'\r\n";
    script += L"$logPath = '" + logEsc + L"'\r\n";
    script += L"$parentPid = " + std::to_wstring(parentPid) + L"\r\n";
    script += L"$relaunch = " + relaunchLit + L"\r\n";
    script += LR"PS(
function Write-UpdLog([string]$msg) {
    try {
        $ts = (Get-Date).ToString('yyyy-MM-dd HH:mm:ss.fff')
        $line = "[$ts] $msg"
        $dir = Split-Path -Parent $logPath
        if ($dir -and -not (Test-Path -LiteralPath $dir)) {
            New-Item -ItemType Directory -Path $dir -Force | Out-Null
        }
        Add-Content -LiteralPath $logPath -Value $line -Encoding UTF8
    } catch {}
}

$protectedTopDirs = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
foreach ($d in @('.tools3000', 'data', 'portable_data', 'config', 'logs', 'screenshots', 'recordings', 'clipboard', 'updates')) {
    [void]$protectedTopDirs.Add($d)
}

$protectedTopFiles = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
foreach ($pf in @('portable.flag', 'unins000.exe', 'unins000.dat')) {
    [void]$protectedTopFiles.Add($pf)
}

function Test-IsProtectedTopEntry([string]$entryName, [bool]$isDir) {
    if ([string]::IsNullOrWhiteSpace($entryName)) { return $true }
    if ($entryName.StartsWith('.update_backup_', [System.StringComparison]::OrdinalIgnoreCase)) { return $true }
    if ($isDir) { return $protectedTopDirs.Contains($entryName) }
    return $protectedTopFiles.Contains($entryName)
}

function Get-ProcessesInTargetDir([string]$normTarget, [string[]]$names) {
    $matched = @{}
    foreach ($name in $names) {
        foreach ($p in @(Get-Process -Name $name -ErrorAction SilentlyContinue)) {
            try {
                $modPath = $p.MainModule.FileName
                if ($modPath -and $modPath.StartsWith($normTarget, [System.StringComparison]::OrdinalIgnoreCase)) {
                    $matched[$p.Id] = $p
                }
            } catch {}
        }
    }
    try {
        $cimProcs = @(Get-CimInstance -ClassName Win32_Process -ErrorAction SilentlyContinue | Where-Object {
            $_.ExecutablePath -and $_.ExecutablePath.StartsWith($normTarget, [System.StringComparison]::OrdinalIgnoreCase)
        })
        foreach ($cp in $cimProcs) {
            $procId = [int]$cp.ProcessId
            if ($procId -gt 0 -and $procId -ne $PID -and -not $matched.ContainsKey($procId)) {
                $pObj = Get-Process -Id $procId -ErrorAction SilentlyContinue
                if ($pObj) { $matched[$procId] = $pObj }
            }
        }
    } catch {}
    return @($matched.Values)
}

$stageDir = Join-Path ([System.IO.Path]::GetTempPath()) ("Tools3000_PortableStage_" + $PID + "_" + [DateTime]::UtcNow.Ticks)
$backupName = ".update_backup_" + [DateTime]::UtcNow.ToString("yyyyMMddHHmmss") + "_" + $PID
$backupDir = Join-Path $targetDir $backupName
$backupCreated = $false
$committed = $false

try {
    Write-UpdLog "[INFO] Portable transactional update started: zip=$zipPath target=$targetDir parentPid=$parentPid"
    if (-not (Test-Path -LiteralPath $zipPath -PathType Leaf)) {
        throw "Portable ZIP not found: $zipPath"
    }
    if (-not (Test-Path -LiteralPath $targetDir -PathType Container)) {
        throw "Target directory not found: $targetDir"
    }

    $normTarget = [System.IO.Path]::GetFullPath($targetDir).TrimEnd('\') + '\'

    # 1. Wait gracefully for parent Tools3000.exe process to exit (force stop on timeout)
    if ($parentPid -gt 0) {
        $deadline = [DateTime]::UtcNow.AddSeconds(15)
        while ([DateTime]::UtcNow -lt $deadline) {
            $proc = Get-Process -Id $parentPid -ErrorAction SilentlyContinue
            if (-not $proc) { break }
            Start-Sleep -Milliseconds 150
        }
        $stillParent = Get-Process -Id $parentPid -ErrorAction SilentlyContinue
        if ($stillParent) {
            Write-UpdLog "[WARN] Parent process $parentPid did not exit within 15s, terminating..."
            try { [void]$stillParent.CloseMainWindow() } catch {}
            Start-Sleep -Milliseconds 500
            Stop-Process -Id $parentPid -Force -ErrorAction SilentlyContinue
            Start-Sleep -Milliseconds 300
        } else {
            Write-UpdLog "[INFO] Parent process exited cleanly."
        }
    }

    # 2. Stop Tools3000_SearchService SCM service if it points to targetDir
    try {
        $svc = Get-Service -Name 'Tools3000_SearchService' -ErrorAction SilentlyContinue
        if ($svc -and $svc.Status -ne 'Stopped') {
            $svcQc = (& sc.exe qc Tools3000_SearchService 2>$null) -join "`n"
            if ($svcQc -and $svcQc.IndexOf($targetDir.TrimEnd('\'), [System.StringComparison]::OrdinalIgnoreCase) -ge 0) {
                Write-UpdLog "[INFO] Stopping SCM service Tools3000_SearchService pointing to targetDir..."
                & sc.exe stop Tools3000_SearchService | Out-Null
                $svcDeadline = [DateTime]::UtcNow.AddSeconds(8)
                while ([DateTime]::UtcNow -lt $svcDeadline) {
                    $curSvc = Get-Service -Name 'Tools3000_SearchService' -ErrorAction SilentlyContinue
                    if (-not $curSvc -or $curSvc.Status -eq 'Stopped') { break }
                    Start-Sleep -Milliseconds 200
                }
            }
        }
    } catch {
        Write-UpdLog "[WARN] SCM service check/stop warning: $($_.Exception.Message)"
    }

    # 3. Stop all Tools3000 companion processes strictly inside targetDir (graceful then force)
    $companionNames = @(
        'Tools3000',
        'Tools3000_GpuiHost',
        'Tools3000_UiHost',
        'Tools3000_Service',
        'Tools3000_WindowKit',
        'Tools3000_Picasa_Viewer'
    )
    $inDirProcs = Get-ProcessesInTargetDir $normTarget $companionNames
    if ($inDirProcs.Count -gt 0) {
        foreach ($p in $inDirProcs) {
            Write-UpdLog "[INFO] Requesting graceful close for targetDir process: $($p.ProcessName) (pid=$($p.Id))"
            try { [void]$p.CloseMainWindow() } catch {}
        }
        $graceDeadline = [DateTime]::UtcNow.AddMilliseconds(2500)
        while ([DateTime]::UtcNow -lt $graceDeadline) {
            $alive = Get-ProcessesInTargetDir $normTarget $companionNames
            if ($alive.Count -eq 0) { break }
            Start-Sleep -Milliseconds 150
        }
        $remaining = Get-ProcessesInTargetDir $normTarget $companionNames
        foreach ($p in $remaining) {
            Write-UpdLog "[WARN] Force stopping remaining targetDir process: $($p.ProcessName) (pid=$($p.Id))"
            Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
        }
        $killDeadline = [DateTime]::UtcNow.AddSeconds(3)
        while ([DateTime]::UtcNow -lt $killDeadline) {
            $aliveAfter = Get-ProcessesInTargetDir $normTarget $companionNames
            if ($aliveAfter.Count -eq 0) { break }
            Start-Sleep -Milliseconds 150
        }
    }

    # 4. Extract verified portable ZIP to isolated staging folder and validate payload
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [System.IO.Compression.ZipFile]::ExtractToDirectory($zipPath, $stageDir)
    $payloadRoot = $stageDir
    if (-not (Test-Path -LiteralPath (Join-Path $payloadRoot 'Tools3000.exe') -PathType Leaf)) {
        $subDirs = @(Get-ChildItem -LiteralPath $stageDir -Directory)
        if ($subDirs.Count -eq 1 -and (Test-Path -LiteralPath (Join-Path $subDirs[0].FullName 'Tools3000.exe') -PathType Leaf)) {
            $payloadRoot = $subDirs[0].FullName
        }
    }
    $stagedExePath = Join-Path $payloadRoot 'Tools3000.exe'
    if (-not (Test-Path -LiteralPath $stagedExePath -PathType Leaf) -or (Get-Item -LiteralPath $stagedExePath).Length -le 0) {
        throw "Invalid portable package: Tools3000.exe missing or empty in extracted archive"
    }
    $stagedCorePath = Join-Path $payloadRoot 'Tools3000Core.dll'
    $payloadHasCoreDll = Test-Path -LiteralPath $stagedCorePath -PathType Leaf

    $rootFull = [System.IO.Path]::GetFullPath($payloadRoot).TrimEnd('\') + '\'
    $payloadFiles = @()
    $payloadRelSet = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
    foreach ($f in @(Get-ChildItem -LiteralPath $payloadRoot -Recurse -File)) {
        $rel = $f.FullName.Substring($rootFull.Length)
        $firstSeg = ($rel -split '[\\/]')[0]
        if (Test-IsProtectedTopEntry $firstSeg $true) {
            continue
        }
        if ($firstSeg.Equals('unins000.exe', [System.StringComparison]::OrdinalIgnoreCase) -or
            $firstSeg.Equals('unins000.dat', [System.StringComparison]::OrdinalIgnoreCase)) {
            continue
        }
        $payloadFiles += $f
        [void]$payloadRelSet.Add(($rel -replace '/', '\'))
    }
    if ($payloadFiles.Count -eq 0) {
        throw "Invalid portable package: no deployable files found in extracted archive"
    }

    # 5. Phase 1 (Transactional Backup): move existing app binaries/resources into .update_backup_<ts>
    #    Strictly never touches .tools3000 / data / portable_data or other protected user directories.
    New-Item -ItemType Directory -Path $backupDir -Force | Out-Null
    $backupCreated = $true
    $existingTopItems = @(Get-ChildItem -LiteralPath $targetDir -Force)
    foreach ($item in $existingTopItems) {
        if (Test-IsProtectedTopEntry $item.Name $item.PSIsContainer) {
            continue
        }
        $backupDest = Join-Path $backupDir $item.Name
        for ($attempt = 1; $attempt -le 8; $attempt++) {
            try {
                Move-Item -LiteralPath $item.FullName -Destination $backupDest -Force
                break
            } catch {
                if ($attempt -eq 8) { throw }
                Start-Sleep -Milliseconds 300
            }
        }
    }
    Write-UpdLog "[INFO] Phase 1 backup completed into $backupDir"

    # 6. Phase 2 (Transactional Write + Verification): copy new payload and verify core binaries
    $copiedCount = 0
    foreach ($f in $payloadFiles) {
        $rel = $f.FullName.Substring($rootFull.Length)
        $destFile = Join-Path $targetDir $rel
        $destParent = Split-Path -Parent $destFile
        if ($destParent -and -not (Test-Path -LiteralPath $destParent)) {
            New-Item -ItemType Directory -Path $destParent -Force | Out-Null
        }
        $copied = $false
        for ($attempt = 1; $attempt -le 8; $attempt++) {
            try {
                Copy-Item -LiteralPath $f.FullName -Destination $destFile -Force
                $copied = $true
                break
            } catch {
                if ($attempt -eq 8) { throw }
                Start-Sleep -Milliseconds 300
            }
        }
        if ($copied) { $copiedCount++ }
    }

    # Verify core executables/DLLs landed intact before committing transaction
    $destExePath = Join-Path $targetDir 'Tools3000.exe'
    $srcExeLen = (Get-Item -LiteralPath $stagedExePath).Length
    if (-not (Test-Path -LiteralPath $destExePath -PathType Leaf) -or (Get-Item -LiteralPath $destExePath).Length -ne $srcExeLen) {
        throw "Integrity check failed: Tools3000.exe missing or truncated after copy"
    }
    if ($payloadHasCoreDll) {
        $destCorePath = Join-Path $targetDir 'Tools3000Core.dll'
        $srcCoreLen = (Get-Item -LiteralPath $stagedCorePath).Length
        if (-not (Test-Path -LiteralPath $destCorePath -PathType Leaf) -or (Get-Item -LiteralPath $destCorePath).Length -ne $srcCoreLen) {
            throw "Integrity check failed: Tools3000Core.dll missing or truncated after copy"
        }
    }

    # Guarantee portable.flag stays present so subsequent updates stay in portable mode
    $flagPath = Join-Path $targetDir 'portable.flag'
    if (-not (Test-Path -LiteralPath $flagPath -PathType Leaf)) {
        [System.IO.File]::WriteAllText($flagPath, "Tools3000 Portable Edition", (New-Object System.Text.UTF8Encoding($false)))
    }

    # 7. Commit transaction: mark committed, clean backup and any legacy obsolete binaries not in new payload
    $committed = $true
    Remove-Item -LiteralPath $backupDir -Recurse -Force -ErrorAction SilentlyContinue

    foreach ($obsoleteRel in @('Tools3000_UiHost.exe', 'Tools3000_NativeUi.dll')) {
        if (-not $payloadRelSet.Contains($obsoleteRel)) {
            $obsPath = Join-Path $targetDir $obsoleteRel
            if (Test-Path -LiteralPath $obsPath -PathType Leaf) {
                Remove-Item -LiteralPath $obsPath -Force -ErrorAction SilentlyContinue
            }
        }
    }
    foreach ($pluginDir in @($targetDir, (Join-Path $targetDir 'plugins'))) {
        if (Test-Path -LiteralPath $pluginDir -PathType Container) {
            foreach ($pf in @(Get-ChildItem -LiteralPath $pluginDir -Filter 'Plugin_*.dll' -File -ErrorAction SilentlyContinue)) {
                $relCheck = $pf.FullName.Substring($normTarget.Length)
                if (-not $payloadRelSet.Contains($relCheck)) {
                    Remove-Item -LiteralPath $pf.FullName -Force -ErrorAction SilentlyContinue
                }
            }
        }
    }

    Write-UpdLog "[OK] Portable transactional update committed ($copiedCount files) into $targetDir"

    # 8. Relaunch updated Tools3000.exe from the exact original portable path
    if ($relaunch) {
        if (Test-Path -LiteralPath $destExePath -PathType Leaf) {
            Start-Process -FilePath $destExePath -WorkingDirectory $targetDir
            Write-UpdLog "[OK] Relaunched updated portable binary: $destExePath"
        }
    }
} catch {
    Write-UpdLog "[ERROR] Portable update failed: $($_.Exception.Message)"
    if ($backupCreated -and -not $committed -and (Test-Path -LiteralPath $backupDir -PathType Container)) {
        Write-UpdLog "[WARN] Rolling back targetDir from backup: $backupDir"
        try {
            foreach ($partial in @(Get-ChildItem -LiteralPath $targetDir -Force -ErrorAction SilentlyContinue)) {
                if (Test-IsProtectedTopEntry $partial.Name $partial.PSIsContainer) {
                    continue
                }
                Remove-Item -LiteralPath $partial.FullName -Recurse -Force -ErrorAction SilentlyContinue
            }
            foreach ($orig in @(Get-ChildItem -LiteralPath $backupDir -Force -ErrorAction SilentlyContinue)) {
                $restoreDest = Join-Path $targetDir $orig.Name
                try {
                    Move-Item -LiteralPath $orig.FullName -Destination $restoreDest -Force
                } catch {
                    Copy-Item -LiteralPath $orig.FullName -Destination $restoreDest -Recurse -Force -ErrorAction SilentlyContinue
                }
            }
            Remove-Item -LiteralPath $backupDir -Recurse -Force -ErrorAction SilentlyContinue
            Write-UpdLog "[OK] Rollback completed; previous working installation restored."
        } catch {
            Write-UpdLog "[ERROR] Rollback encountered an error (backup preserved at $backupDir): $($_.Exception.Message)"
        }
    }
    if ($relaunch -and (Test-Path -LiteralPath $zipPath -PathType Leaf)) {
        try { Start-Process -FilePath 'explorer.exe' -ArgumentList ('/select,"' + $zipPath + '"') } catch {}
    }
    exit 1
} finally {
    if (Test-Path -LiteralPath $stageDir) {
        Remove-Item -LiteralPath $stageDir -Recurse -Force -ErrorAction SilentlyContinue
    }
    try {
        $selfPath = $MyInvocation.MyCommand.Path
        if ($selfPath -and (Test-Path -LiteralPath $selfPath -PathType Leaf)) {
            Remove-Item -LiteralPath $selfPath -Force -ErrorAction SilentlyContinue
        }
    } catch {}
}
)PS";
    return script;
}

bool UpdateChecker::launchPortableInPlaceUpdater(
    const std::filesystem::path& zipPath,
    const std::filesystem::path& targetDir,
    uint32_t parentPid,
    std::string& outError,
    bool relaunchAfterUpdate,
    std::filesystem::path* outScriptPath) {
    std::error_code ec;
    if (!std::filesystem::exists(zipPath, ec) || !std::filesystem::is_directory(targetDir, ec)) {
        outError = "file_missing";
        return false;
    }

    const std::filesystem::path scriptDir = zipPath.parent_path();
    const std::wstring stamp = std::to_wstring(GetCurrentProcessId()) + L"_" + std::to_wstring(GetTickCount64());
    const std::filesystem::path scriptPath = scriptDir / (L"apply-portable-update-" + stamp + L".ps1");
    const std::filesystem::path logPath = scriptDir / L"portable-update.log";

    const std::wstring scriptW =
        buildPortableUpdaterScript(zipPath, targetDir, logPath, parentPid, relaunchAfterUpdate);
    const std::string scriptUtf8 = WinUtils::wstringToUtf8(scriptW);
    {
        std::ofstream ofs(scriptPath, std::ios::binary | std::ios::trunc);
        if (!ofs) {
            outError = "write_script_failed";
            return false;
        }
        // UTF-8 BOM guarantees Windows PowerShell 5.1 parses Chinese / 8-language paths cleanly
        static constexpr unsigned char kUtf8Bom[3] = {0xEF, 0xBB, 0xBF};
        ofs.write(reinterpret_cast<const char*>(kUtf8Bom), 3);
        ofs.write(scriptUtf8.data(), static_cast<std::streamsize>(scriptUtf8.size()));
    }
    if (outScriptPath) {
        *outScriptPath = scriptPath;
    }

    const std::wstring psExe = resolvePowerShellExecutable();
    const std::wstring psArgs =
        L"-NoProfile -NonInteractive -WindowStyle Hidden -ExecutionPolicy Bypass -File \"" +
        scriptPath.wstring() + L"\"";

    // 若目标目录当前无直接写入权限且未提权（如便携版放置于 Program Files），自动经 UAC runas 提权运行更新脚本
    const bool needElevation = !WinUtils::isCurrentProcessElevated() && !canWriteToDirectory(targetDir);
    if (needElevation) {
        LOG_INFO("UpdateChecker: portable target directory requires elevation, launching updater via runas");
        const HRESULT comHr = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        const bool needUninit = SUCCEEDED(comHr);
        SHELLEXECUTEINFOW sei{};
        sei.cbSize = sizeof(sei);
        sei.fMask = SEE_MASK_NOCLOSEPROCESS;
        sei.lpVerb = L"runas";
        sei.lpFile = psExe.c_str();
        sei.lpParameters = psArgs.c_str();
        sei.lpDirectory = scriptDir.wstring().c_str();
        sei.nShow = SW_HIDE;
        const BOOL elevatedOk = ShellExecuteExW(&sei);
        const DWORD elevErr = elevatedOk ? ERROR_SUCCESS : GetLastError();
        if (sei.hProcess) {
            CloseHandle(sei.hProcess);
        }
        if (needUninit) {
            CoUninitialize();
        }
        if (!elevatedOk) {
            outError = (elevErr == ERROR_CANCELLED) ? "elevation_cancelled" : "launch_failed";
            std::filesystem::remove(scriptPath, ec);
            return false;
        }
        return true;
    }

    std::wstring cmdLine = L"\"" + psExe + L"\" " + psArgs;

    STARTUPINFOW si{};
    si.cb = sizeof(si);
    si.dwFlags = STARTF_USESHOWWINDOW;
    si.wShowWindow = SW_HIDE;
    PROCESS_INFORMATION pi{};

    DWORD flags = CREATE_BREAKAWAY_FROM_JOB | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW;
    BOOL ok = CreateProcessW(
        nullptr, cmdLine.data(), nullptr, nullptr, FALSE, flags,
        nullptr, scriptDir.wstring().c_str(), &si, &pi);
    if (!ok) {
        // 某些受限嵌套 Job 环境禁止 BREAKAWAY 时，降级为标准独立进程组启动
        flags = CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW;
        ok = CreateProcessW(
            nullptr, cmdLine.data(), nullptr, nullptr, FALSE, flags,
            nullptr, scriptDir.wstring().c_str(), &si, &pi);
    }
    if (!ok) {
        outError = "launch_failed";
        std::filesystem::remove(scriptPath, ec);
        return false;
    }

    if (pi.hThread) CloseHandle(pi.hThread);
    if (pi.hProcess) CloseHandle(pi.hProcess);
    return true;
}

void UpdateChecker::setExitForUpdateCallback(std::function<void()> callback) {
    std::lock_guard stLock(m_stateMutex);
    m_exitForUpdateCallback = std::move(callback);
}

bool UpdateChecker::installDownloadedUpdate(std::string& outError) {
    if (m_stopping.load()) {
        outError = "stopping";
        return false;
    }
    if (m_launchingInstaller.exchange(true)) {
        outError = "already_launching";
        return false;
    }
    struct LaunchGuard {
        std::atomic<bool>& flag;
        bool release = true;
        ~LaunchGuard() {
            if (release) flag.store(false);
        }
    } guard{m_launchingInstaller, true};

    std::string filePathUtf8;
    bool portableMode = false;
    std::function<void()> exitCallback;
    {
        std::lock_guard stLock(m_stateMutex);
        if (m_state.status != "readyToInstall" || m_state.downloadedFilePath.empty()) {
            outError = "not_ready";
            return false;
        }
        filePathUtf8 = m_state.downloadedFilePath;
        portableMode = m_state.isPortable;
        exitCallback = m_exitForUpdateCallback;
    }

    const std::filesystem::path targetPath(WinUtils::utf8ToWstring(filePathUtf8));
    const std::filesystem::path updatesDir = getUpdatesDirectory();
    std::error_code ec;
    const auto canonTarget = std::filesystem::weakly_canonical(targetPath, ec);
    const auto canonUpdates = std::filesystem::weakly_canonical(updatesDir, ec);
    if (!std::filesystem::exists(canonTarget, ec)) {
        outError = "file_missing";
        return false;
    }
    // 路径防穿越：严禁执行 updates 目录外的任何文件
    const std::wstring targetW = canonTarget.wstring();
    const std::wstring dirW = canonUpdates.wstring();
    if (targetW.size() <= dirW.size() ||
        _wcsnicmp(targetW.c_str(), dirW.c_str(), dirW.size()) != 0) {
        outError = "invalid_path";
        return false;
    }

    const std::wstring extW = canonTarget.extension().wstring();
    const bool isZipExt = (_wcsicmp(extW.c_str(), L".zip") == 0);
    const bool isExeExt = (_wcsicmp(extW.c_str(), L".exe") == 0);
    // 严格按下载资产真实扩展名路由执行路径，彻底杜绝把 .exe 误喂给 ZIP 解压器或把 .zip 误当安装器执行
    if (isZipExt) {
        if (!portableMode) {
            LOG_WARN("UpdateChecker: downloaded asset is .zip while portableMode=false; routing strictly by .zip extension");
        }
        const auto currentExeDir = WinUtils::getExeDirectory();
        if (!launchPortableInPlaceUpdater(
                canonTarget, currentExeDir, static_cast<uint32_t>(GetCurrentProcessId()),
                outError, /*relaunchAfterUpdate=*/true)) {
            LOG_WARN("UpdateChecker: portable in-place updater launch failed (err={}), opening folder fallback", outError);
            return WinUtils::openFolderAndSelectItem(targetW);
        }
        guard.release = false;
        LOG_INFO("UpdateChecker: launched portable in-place updater for targetDir");
        if (exitCallback) {
            exitCallback();
        }
        return true;
    }

    if (!isExeExt) {
        outError = "unsupported_asset";
        return false;
    }
    if (portableMode) {
        LOG_WARN("UpdateChecker: downloaded asset is .exe while portableMode=true; routing strictly to installer");
    }

    const std::wstring installerParams = buildInstallerParametersForDir(WinUtils::getExeDirectory());
    const std::wstring workDir = canonTarget.parent_path().wstring();
    bool launched = false;
    DWORD launchErr = ERROR_SUCCESS;

    // 当当前进程已提权时，优先使用 CreateProcessW + CREATE_BREAKAWAY_FROM_JOB | CREATE_NEW_PROCESS_GROUP
    // 直接启动安装包（零额外 UAC 弹窗且彻底脱离当前进程 Job Object）；否则经 ShellExecuteExW("runas")
    // 交由系统 Appinfo 服务跨进程提权启动（天然脱离父进程树与 Job Object）。
    if (WinUtils::isCurrentProcessElevated()) {
        std::wstring cmdLine = L"\"" + targetW + L"\" " + installerParams;
        STARTUPINFOW si{};
        si.cb = sizeof(si);
        si.dwFlags = STARTF_USESHOWWINDOW;
        si.wShowWindow = SW_SHOWNORMAL;
        PROCESS_INFORMATION pi{};
        const DWORD flags = CREATE_BREAKAWAY_FROM_JOB | CREATE_NEW_PROCESS_GROUP;
        if (CreateProcessW(targetW.c_str(), cmdLine.data(), nullptr, nullptr, FALSE, flags,
                           nullptr, workDir.c_str(), &si, &pi)) {
            if (pi.hThread) CloseHandle(pi.hThread);
            if (pi.hProcess) CloseHandle(pi.hProcess);
            launched = true;
        } else {
            launchErr = GetLastError();
            LOG_WARN("UpdateChecker: CreateProcessW breakaway launch failed (err={}), falling back to ShellExecuteExW",
                     launchErr);
        }
    }

    if (!launched) {
        const HRESULT comHr = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        const bool needUninit = SUCCEEDED(comHr);
        SHELLEXECUTEINFOW sei{};
        sei.cbSize = sizeof(sei);
        sei.fMask = SEE_MASK_NOCLOSEPROCESS;
        sei.lpVerb = WinUtils::isCurrentProcessElevated() ? L"open" : L"runas";
        sei.lpFile = targetW.c_str();
        sei.lpParameters = installerParams.c_str();
        sei.lpDirectory = workDir.c_str();
        sei.nShow = SW_SHOWNORMAL;
        if (ShellExecuteExW(&sei)) {
            if (sei.hProcess) CloseHandle(sei.hProcess);
            launched = true;
        } else {
            launchErr = GetLastError();
        }
        if (needUninit) CoUninitialize();
    }

    if (!launched) {
        if (launchErr == ERROR_CANCELLED) {
            LOG_INFO("UpdateChecker: update installation cancelled by user at UAC prompt");
            outError = "cancelled";
        } else {
            LOG_WARN("UpdateChecker: failed to launch installer, err={}", launchErr);
            outError = "launch_failed";
        }
        return false;
    }

    // 安装器已成功启动：保持 m_launchingInstaller 锁死防重复点击，并触发当前旧实例延迟优雅退场，
    // 让安装器 0 锁无阻完成升级并自动拉起新版。
    guard.release = false;
    LOG_INFO("UpdateChecker: launched verified update installer");
    if (exitCallback) {
        exitCallback();
    }
    return true;
}

void UpdateChecker::workerMain(std::stop_token stopToken, bool autoDownloadIfAvailable, bool isForcedCheck) {
    struct BusyGuard {
        std::atomic<bool>& flag;
        ~BusyGuard() noexcept { flag.store(false); }
    } busyGuard{m_busy};

    UpdateStateSnapshot next{};
    next.status = "error";
    next.currentVersion = currentVersion();
    next.isPortable = isRunningPortableMode();
    next.error = "network";

    HINTERNET session = nullptr;
    (void)session;
    bool primaryResolved = false;
    DWORD primaryStatusCode = 0;

    auto applyReleaseJsonResponse = [&](const std::string& body) -> bool {
        try {
            const auto response = json::parse(body);
            const std::string tagName = response.value("tag_name", "");
            const std::string releaseName = response.value("name", "");
            std::string releaseUrl = response.value("html_url", "");
            if (releaseUrl.empty()) {
                releaseUrl = "https://github.com/yuan278501381/Tools3000/releases";
            }

            std::string latestVersion = extractVersionString(tagName);
            if (latestVersion.empty()) {
                latestVersion = extractVersionString(releaseName);
            }
            if (latestVersion.empty()) {
                latestVersion = currentVersion();
            }

            const bool available = UpdateChecker::isNewerVersion(latestVersion, currentVersion());
            next.status = available ? "available" : "upToDate";
            next.hasUpdate = available;
            next.latestVersion = "v" + latestVersion;
            next.releaseUrl = releaseUrl;
            next.error.clear();

            next.releaseNotes = formatReleaseNotesSummary(response.value("body", ""), 600);

            if (available) {
                const auto picked = pickBestAsset(response, next.isPortable);
                next.assetName = picked.assetName;
                next.downloadUrl = picked.downloadUrl;
                next.mirrorDownloadUrl = picked.mirrorDownloadUrl;
                next.checksumUrl = picked.checksumUrl;
                next.assetSize = picked.sizeBytes;

                // 若本地 updates 缓存已存在同版安装包，必须通过 SHA-256 + 单调信任策略验真才标记 readyToInstall
                if (!next.assetName.empty()) {
                    const auto cachedPath = getUpdatesDirectory() / WinUtils::utf8ToWstring(next.assetName);
                    std::error_code ec;
                    if (std::filesystem::exists(cachedPath, ec) &&
                        (next.assetSize == 0 || std::filesystem::file_size(cachedPath, ec) == next.assetSize)) {
                        std::string expected;
                        bool sigPresent = false;
                        bool sigValid = false;
                        std::string sigFailReason;
                        if (!next.checksumUrl.empty() && isOfficialGitHubDownloadUrl(next.checksumUrl)) {
                            std::string sumsBody;
                            if (fetchSmallHttpsText(next.checksumUrl, stopToken, m_requestMutex, m_activeRequest, sumsBody)) {
                                expected = extractExpectedSha256ForAsset(sumsBody, next.assetName);
                                const std::string sigUrl = next.checksumUrl + ".sig";
                                std::string sigBody;
                                if (isOfficialGitHubDownloadUrl(sigUrl) &&
                                    fetchSmallHttpsText(sigUrl, stopToken, m_requestMutex, m_activeRequest, sigBody) &&
                                    !trimAscii(sigBody).empty()) {
                                    sigPresent = true;
                                    std::string matchedKeyId;
                                    sigValid = verifyOfficialReleaseManifest(sumsBody, sigBody, matchedKeyId, sigFailReason);
                                }
                            }
                        }
                        std::string cacheFailReason;
                        std::string cacheDetail;
                        bool cacheTerminal = false;
                        const bool requireSig = isProductionPingBuild();
                        if (!expected.empty() &&
                            verifyDownloadedAssetWithPolicy(
                                cachedPath, next.assetName, expected, requireSig,
                                sigPresent, sigValid, sigFailReason,
                                cacheFailReason, cacheDetail, cacheTerminal)) {
                            next.status = "readyToInstall";
                            next.downloadedBytes = std::filesystem::file_size(cachedPath, ec);
                            next.progress = 100;
                            next.downloadedFilePath = WinUtils::wstringToUtf8(cachedPath.wstring());
                        }
                    }
                }
            }
            ConfigManager::instance().set("/update/lastSuccessUnix", unixNow());
            return true;
        } catch (const std::exception& e) {
            LOG_WARN("更新响应解析失败: {}", e.what());
            next.status = "error";
            next.error = "invalidResponse";
            return false;
        }
    };

    // Pre-release / Beta 测试通道：仅在用户显式启用 /general/receiveBetaUpdates 或当前运行预发布版本时启用，
    // 查询 /releases 列表并按 SemVer 2.0 选取最高发行版（涵盖 Pre-release 与未来正式版无缝毕业），绝不污染正式版用户。
    const bool wantPreReleaseChannel =
        ConfigManager::instance().get<bool>(ReceiveBetaUpdatesConfigKey, false) ||
        isPreReleaseVersion(currentVersion());

    if (wantPreReleaseChannel && !stopToken.stop_requested()) {
        const auto ghListRes = fetchHttpsJsonGet(
            ApiHost,
            AllReleasesPath,
            RequestHeaders,
            RequestTimeoutMs,
            stopToken,
            m_requestMutex,
            m_activeRequest);
        primaryStatusCode = ghListRes.statusCode;
        if (ghListRes.statusCode == 200 && ghListRes.error.empty() && !stopToken.stop_requested()) {
            const std::string pickedReleaseJson = selectBestReleaseJsonFromList(ghListRes.body, true);
            if (!pickedReleaseJson.empty()) {
                primaryResolved = applyReleaseJsonResponse(pickedReleaseJson);
                if (primaryResolved) {
                    LOG_INFO("UpdateChecker: resolved release via Beta/Pre-release channel ({})", next.latestVersion);
                }
            }
        } else if (!stopToken.stop_requested()) {
            LOG_INFO("UpdateChecker: Beta/Pre-release channel unavailable (http={}, err={}), falling back to stable channels",
                     ghListRes.statusCode, ghListRes.error);
        }
    }

    // 第 1 级通道：api.tools3000.org 边缘缓存网关（消除 GitHub 403 限流，并在用户开启开关时附带零隐私本地去重计数）
    if (!primaryResolved && !stopToken.stop_requested()) {
        auto& cfg = ConfigManager::instance();
        const bool allowPing = isProductionPingBuild() &&
                               !isAutomatedTestEnvironment() &&
                               cfg.get<bool>(AnonymousUpdatePingConfigKey, true);
        const auto todayBuckets = computeUtcCalendarBuckets(unixNow());
        const std::string lastDay = cfg.get<std::string>(LastPingDayConfigKey, "");
        const std::string lastDayVer = cfg.get<std::string>(LastPingDayVersionConfigKey, "");
        const std::string lastWeek = cfg.get<std::string>(LastPingWeekConfigKey, "");
        const std::string lastMonth = cfg.get<std::string>(LastPingMonthConfigKey, "");
#if defined(_M_ARM64) || defined(__aarch64__)
        constexpr const char* kArchTag = "arm64";
#else
        constexpr const char* kArchTag = "x64";
#endif
        const std::string osClass = detectWindowsOsClass();
        const std::string langTag = normalizeGatewayLangCode(UiI18n::getEffectiveLanguageTag());
        const std::string osPrimaryLang = UiI18n::detectSystemOsPrimaryLangBucket();
        const std::string pkgChannel = detectDistributionChannel(WinUtils::getExeDirectory(), next.isPortable);
        const auto pingSpec = buildGatewayLatestRequest(
            currentVersion(), kArchTag, osClass, langTag, pkgChannel,
            allowPing, todayBuckets, lastDay, lastWeek, lastMonth, lastDayVer, osPrimaryLang);

        const auto gwRes = fetchHttpsJsonGet(
            GatewayHost,
            WinUtils::utf8ToWstring(pingSpec.queryPath),
            GatewayRequestHeaders,
            GatewayTimeoutMs,
            stopToken,
            m_requestMutex,
            m_activeRequest);

        if (gwRes.statusCode == 200 && gwRes.error.empty() && !stopToken.stop_requested()) {
            if (isTrustedGatewayReleasePayload(gwRes.body) && applyReleaseJsonResponse(gwRes.body)) {
                // 若网关宣称存在新版本但未包含官方 GitHub 白名单安装包链接，拒绝网关响应并回退官方源
                if (!next.hasUpdate || !next.downloadUrl.empty()) {
                    primaryResolved = true;
                    // 优先以服务端权威 UTC 桶落盘去重日期并立即同步刷盘，杜绝本机时钟漂移或异常退出双计
                    const auto& commitBuckets = gwRes.hasServerBuckets ? gwRes.serverBuckets : todayBuckets;
                    bool mutatedDedup = false;
                    if (pingSpec.countDay && !commitBuckets.day.empty()) {
                        cfg.set(LastPingDayConfigKey, commitBuckets.day);
                        mutatedDedup = true;
                    }
                    if (pingSpec.countDay || pingSpec.countVersionUpgrade) {
                        const std::string cleanVer = parseStrictSemVerString(currentVersion());
                        if (!cleanVer.empty()) {
                            cfg.set(LastPingDayVersionConfigKey, cleanVer);
                            mutatedDedup = true;
                        }
                    }
                    if (pingSpec.countWeek && !commitBuckets.week.empty()) {
                        cfg.set(LastPingWeekConfigKey, commitBuckets.week);
                        mutatedDedup = true;
                    }
                    if (pingSpec.countMonth && !commitBuckets.month.empty()) {
                        cfg.set(LastPingMonthConfigKey, commitBuckets.month);
                        mutatedDedup = true;
                    }
                    if (mutatedDedup) {
                        (void)cfg.flush();
                    }
                    LOG_INFO("UpdateChecker: resolved latest release via api.tools3000.org gateway");
                } else {
                    LOG_WARN("UpdateChecker: gateway response lacked trusted GitHub assets, falling back to GitHub API");
                    next = UpdateStateSnapshot{};
                    next.status = "error";
                    next.currentVersion = currentVersion();
                    next.isPortable = isRunningPortableMode();
                    next.error = "network";
                }
            } else {
                LOG_WARN("UpdateChecker: gateway response failed trust validation (e.g. parked/expired domain), falling back to GitHub API");
                next = UpdateStateSnapshot{};
                next.status = "error";
                next.currentVersion = currentVersion();
                next.isPortable = isRunningPortableMode();
                next.error = "network";
            }
        } else if (!stopToken.stop_requested()) {
            LOG_INFO("UpdateChecker: gateway api.tools3000.org unavailable (http={}, err={}), falling back to GitHub API",
                     gwRes.statusCode, gwRes.error);
        }
    }

    // 第 2 级通道：直连 GitHub Releases API（当边缘网关暂不可达时无感回退）
    if (!primaryResolved && !stopToken.stop_requested()) {
        const auto ghRes = fetchHttpsJsonGet(
            ApiHost,
            LatestReleasePath,
            RequestHeaders,
            RequestTimeoutMs,
            stopToken,
            m_requestMutex,
            m_activeRequest);
        primaryStatusCode = ghRes.statusCode;

        if (!ghRes.error.empty()) {
            next.status = "error";
            next.error = ghRes.error;
        } else if (ghRes.statusCode == 200 && !stopToken.stop_requested()) {
            primaryResolved = applyReleaseJsonResponse(ghRes.body);
        } else if (ghRes.statusCode == 404) {
            next.status = "unavailable";
            next.error = "noPublishedRelease";
        } else if (ghRes.statusCode == 403 || ghRes.statusCode == 429) {
            next.status = "error";
            next.error = "rateLimited";
        } else {
            next.status = "error";
            next.error = "http" + std::to_string(ghRes.statusCode);
        }
    }

    const bool shouldTryFallback =
        !primaryResolved &&
        !stopToken.stop_requested() &&
        (next.error == "rateLimited" ||
         next.error == "network" ||
         (primaryStatusCode >= 500 && primaryStatusCode < 600));

    if (shouldTryFallback) {
        LOG_WARN("UpdateChecker: primary API channel failed ({}), trying zero-rate-limit fallback channels", next.error);
        std::string fallbackVersion = resolveLatestVersionFromWebRedirect(
            stopToken, m_requestMutex, m_activeRequest);
        if (fallbackVersion.empty() && !stopToken.stop_requested()) {
            fallbackVersion = resolveLatestVersionFromScoopManifest(
                stopToken, m_requestMutex, m_activeRequest);
        }
        if (!fallbackVersion.empty() && !stopToken.stop_requested()) {
            const bool available = UpdateChecker::isNewerVersion(fallbackVersion, currentVersion());
            next.status = available ? "available" : "upToDate";
            next.hasUpdate = available;
            next.latestVersion = "v" + fallbackVersion;
            next.releaseUrl =
                "https://github.com/yuan278501381/Tools3000/releases/tag/v" + fallbackVersion;
            next.releaseNotes.clear();
            next.assetName.clear();
            next.downloadUrl.clear();
            next.mirrorDownloadUrl.clear();
            next.checksumUrl.clear();
            next.assetSize = 0;
            next.downloadedBytes = 0;
            next.progress = 0;
            next.downloadedFilePath.clear();
            next.error.clear();

            if (available) {
#if defined(_M_ARM64) || defined(__aarch64__)
                constexpr bool kWantArm64 = true;
#else
                constexpr bool kWantArm64 = false;
#endif
                const std::string candidateAsset =
                    buildStandardReleaseAssetName(fallbackVersion, next.isPortable, kWantArm64);
                const std::string checksumUrl =
                    "https://github.com/yuan278501381/Tools3000/releases/download/v" +
                    fallbackVersion + "/SHA256SUMS.txt";
                if (!candidateAsset.empty() && isSafeAssetFileName(candidateAsset)) {
                    std::string sumsBody;
                    if (fetchSmallHttpsText(checksumUrl, stopToken, m_requestMutex,
                                            m_activeRequest, sumsBody)) {
                        const std::string expectedHash =
                            extractExpectedSha256ForAsset(sumsBody, candidateAsset);
                        const std::string candidateDownloadUrl =
                            "https://github.com/yuan278501381/Tools3000/releases/download/v" +
                            fallbackVersion + "/" + candidateAsset;
                        if (!expectedHash.empty() &&
                            isOfficialGitHubDownloadUrl(candidateDownloadUrl)) {
                            next.assetName = candidateAsset;
                            next.downloadUrl = candidateDownloadUrl;
                            next.mirrorDownloadUrl = buildCandidateMirrorDownloadUrl(
                                "v" + fallbackVersion, candidateAsset);
                            next.checksumUrl = checksumUrl;

                            // 若本地 updates/ 缓存已存在同版安装包并通过官方 SHA-256 + 信任策略校验，直接标记就绪
                            const auto cachedPath =
                                getUpdatesDirectory() / WinUtils::utf8ToWstring(next.assetName);
                            std::error_code ec;
                            if (std::filesystem::exists(cachedPath, ec)) {
                                const uint64_t cachedSize = std::filesystem::file_size(cachedPath, ec);
                                bool sigPresent = false;
                                bool sigValid = false;
                                std::string sigFailReason;
                                const std::string sigUrl = checksumUrl + ".sig";
                                std::string sigBody;
                                if (isOfficialGitHubDownloadUrl(sigUrl) &&
                                    fetchSmallHttpsText(sigUrl, stopToken, m_requestMutex, m_activeRequest, sigBody) &&
                                    !trimAscii(sigBody).empty()) {
                                    sigPresent = true;
                                    std::string matchedKeyId;
                                    sigValid = verifyOfficialReleaseManifest(sumsBody, sigBody, matchedKeyId, sigFailReason);
                                }
                                std::string cacheFailReason;
                                std::string cacheDetail;
                                bool cacheTerminal = false;
                                if (!ec && cachedSize > 0 &&
                                    verifyDownloadedAssetWithPolicy(
                                        cachedPath, next.assetName, expectedHash, isProductionPingBuild(),
                                        sigPresent, sigValid, sigFailReason,
                                        cacheFailReason, cacheDetail, cacheTerminal)) {
                                    next.status = "readyToInstall";
                                    next.assetSize = cachedSize;
                                    next.downloadedBytes = cachedSize;
                                    next.progress = 100;
                                    next.downloadedFilePath =
                                        WinUtils::wstringToUtf8(cachedPath.wstring());
                                }
                            }
                        }
                    }
                }
            }

            if (!stopToken.stop_requested()) {
                ConfigManager::instance().set("/update/lastSuccessUnix", unixNow());
                LOG_INFO("UpdateChecker: fallback channel resolved latest version v{}", fallbackVersion);
            }
        }
    }

    bool shouldAutoDownload = false;
    bool shadowSupersedeDownload = false;
    if (!stopToken.stop_requested()) {
        LOG_INFO("更新检查完成: {}", next.status);
        {
            std::lock_guard stLock(m_stateMutex);
            const std::string prevDismissed = readDismissedVersion();
            if (next.hasUpdate && !prevDismissed.empty() &&
                isNewerVersion(next.latestVersion, prevDismissed)) {
                writeDismissedVersion("");
                LOG_INFO("UpdateChecker: newer release {} supersedes dismissed version {}, clearing dismissal",
                         next.latestVersion, prevDismissed);
            }
            const bool isDismissed =
                next.hasUpdate && isSameVersionTag(next.latestVersion, readDismissedVersion());

            std::error_code readyEc;
            const bool hasValidStagedReady =
                (m_state.status == "readyToInstall" && !m_state.downloadedFilePath.empty() &&
                 std::filesystem::exists(WinUtils::utf8ToWstring(m_state.downloadedFilePath), readyEc));

            if (hasValidStagedReady &&
                shouldPreserveStagedReadyPackage(
                    m_state.status, m_state.latestVersion, m_state.downloadedFilePath,
                    next.status, next.latestVersion, next.hasUpdate)) {
                // 后台续检断网或仍是同版：原封不动保留已验真的本地就绪包，绝不闪错或清掉已就绪状态
                if (isForcedCheck) {
                    broadcastStateLocked(/*emitLegacyResult=*/true, /*emitToast=*/false);
                }
            } else if (hasValidStagedReady && !isForcedCheck && autoDownloadIfAvailable &&
                       next.hasUpdate && !isDismissed && next.status == "available" &&
                       !next.downloadUrl.empty() &&
                       isNewerVersion(next.latestVersion, m_state.latestVersion)) {
                // 连续发版影子升级：保留旧版 readyToInstall 随时可装，静默在后台拉取更新版，验签落盘后再原子切换
                if (next.latestVersion != m_downloadRetryVersion) {
                    m_downloadRetryVersion = next.latestVersion;
                    m_autoDownloadFailures = 0;
                    m_nextAutoDownloadRetryUnix = 0;
                }
                m_shadowPendingRelease = next;
                shouldAutoDownload = true;
                shadowSupersedeDownload = true;
                LOG_INFO("UpdateChecker: newer release {} detected while {} is staged; downloading in shadow mode",
                         next.latestVersion, m_state.latestVersion);
            } else {
                m_shadowPendingRelease.reset();
                if (next.hasUpdate && next.latestVersion != m_downloadRetryVersion) {
                    m_downloadRetryVersion = next.latestVersion;
                    m_autoDownloadFailures = 0;
                    m_nextAutoDownloadRetryUnix = 0;
                }
                if (next.hasUpdate && !m_terminalFailVersion.empty() &&
                    !isSameVersionTag(next.latestVersion, m_terminalFailVersion)) {
                    m_terminalFailVersion.clear();
                    m_terminalFailSha256.clear();
                    m_terminalFailError.clear();
                    m_terminalFailDetail.clear();
                }

                // 若当前最新正式版已触发确定性验签熔断且非手动强检，保留错误诊断并禁止继续后台自动重下
                const bool isTerminalBlocked =
                    next.hasUpdate && !isForcedCheck && !m_terminalFailVersion.empty() &&
                    isSameVersionTag(next.latestVersion, m_terminalFailVersion);
                if (isTerminalBlocked) {
                    next.error = m_terminalFailError;
                    next.verificationDetail = m_terminalFailDetail;
                    next.manualUpgradeRecommended = true;
                }

                m_state = next;
                shouldAutoDownload = autoDownloadIfAvailable &&
                                     !isTerminalBlocked &&
                                     m_state.hasUpdate &&
                                     !isDismissed &&
                                     m_state.status == "available" &&
                                     !m_state.downloadUrl.empty();
                broadcastStateLocked(/*emitLegacyResult=*/true, /*emitToast=*/!shouldAutoDownload && !isDismissed);
            }
        }
    }

    if (!stopToken.stop_requested()) {
        sendDecoupledMonthlyInsights(stopToken, computeUtcCalendarBuckets(unixNow()));
    }
    m_busy = false;

    if (shouldAutoDownload && !stopToken.stop_requested()) {
        (void)startDownloadInternal(/*isAutoTriggered=*/true, shadowSupersedeDownload);
    }
}

void UpdateChecker::downloadWorkerMain(std::stop_token stopToken, bool isAutoTriggered, bool shadowSupersede) {
    struct DownloadBusyGuard {
        std::atomic<bool>& flag;
        ~DownloadBusyGuard() noexcept { flag.store(false); }
    } dlBusyGuard{m_downloading};

    std::string officialDownloadUrl;
    std::string mirrorDownloadUrl;
    std::string checksumUrl;
    std::string assetName;
    std::string targetVersion;
    uint64_t expectedSize = 0;
    UpdateStateSnapshot shadowCandidate{};
    {
        std::lock_guard stLock(m_stateMutex);
        const UpdateStateSnapshot* src = (shadowSupersede && m_shadowPendingRelease.has_value())
            ? &(*m_shadowPendingRelease)
            : &m_state;
        officialDownloadUrl = src->downloadUrl;
        mirrorDownloadUrl = src->mirrorDownloadUrl;
        checksumUrl = src->checksumUrl;
        assetName = src->assetName;
        targetVersion = src->latestVersion;
        expectedSize = src->assetSize;
        if (shadowSupersede && m_shadowPendingRelease.has_value()) {
            shadowCandidate = *m_shadowPendingRelease;
        } else {
            m_state.status = "downloading";
            m_state.downloadedBytes = 0;
            m_state.progress = 0;
            m_state.error.clear();
            broadcastStateLocked(false, false);
        }
    }

    if (mirrorDownloadUrl.empty() && !targetVersion.empty() && !assetName.empty()) {
        mirrorDownloadUrl = buildCandidateMirrorDownloadUrl(targetVersion, assetName);
    }

    // 权威清单校验：优先直连官方 GitHub 拉取 SHA256SUMS.txt + SHA256SUMS.txt.sig；
    // 若直连官方失败且开启 R2 镜像，仅当镜像清单通过硬编码官方 Ed25519 公钥密码学验签后才予采信（零信任闭环）。
    std::string authoritativeExpectedSha256;
    std::string authoritativeSumsBody;
    std::string authoritativeSigBody;
    bool ed25519SigPresent = false;
    bool ed25519SigValid = false;
    std::string ed25519KeyId;
    std::string ed25519FailReason;
    bool checksumCheckedOnce = false;
    const bool mirrorEnabledForChecksum = ConfigManager::instance().get<bool>(UpdateMirrorEnabledConfigKey, true);

    auto ensureAuthoritativeChecksum = [&]() {
        if (checksumCheckedOnce || stopToken.stop_requested()) {
            return;
        }
        auto evaluateSigForBody = [&](const std::string& sums, const std::string& sig) -> bool {
            if (trimAscii(sig).empty()) return false;
            ed25519SigPresent = true;
            ed25519SigValid = verifyOfficialReleaseManifest(sums, sig, ed25519KeyId, ed25519FailReason);
            if (ed25519SigValid) {
                LOG_INFO("UpdateChecker: Ed25519 release manifest signature verified (keyId={}, asset={})",
                         ed25519KeyId, assetName);
            } else {
                LOG_WARN("UpdateChecker: Ed25519 release manifest signature rejected (asset={}, reason={})",
                         assetName, ed25519FailReason);
            }
            return ed25519SigValid;
        };

        // 1. 首选官方 GitHub 下载 SHA256SUMS.txt 与可选 SHA256SUMS.txt.sig
        if (!checksumUrl.empty() && isOfficialGitHubDownloadUrl(checksumUrl)) {
            std::string sumsBody;
            if (fetchSmallHttpsText(checksumUrl, stopToken, m_requestMutex, m_activeDownloadRequest, sumsBody)) {
                const std::string extracted = extractExpectedSha256ForAsset(sumsBody, assetName);
                if (!extracted.empty()) {
                    authoritativeSumsBody = std::move(sumsBody);
                    authoritativeExpectedSha256 = extracted;
                    checksumCheckedOnce = true;

                    const std::string officialSigUrl = checksumUrl + ".sig";
                    std::string sigBody;
                    if (isOfficialGitHubDownloadUrl(officialSigUrl) &&
                        fetchSmallHttpsText(officialSigUrl, stopToken, m_requestMutex, m_activeDownloadRequest, sigBody) &&
                        !trimAscii(sigBody).empty()) {
                        authoritativeSigBody = std::move(sigBody);
                        (void)evaluateSigForBody(authoritativeSumsBody, authoritativeSigBody);
                    } else if (mirrorEnabledForChecksum && !targetVersion.empty()) {
                        // 官方 .sig 拉取失败时，可从 R2 拉取 .sig 并用内置官方公钥验真
                        const std::string mirrorSigUrl =
                            buildCandidateMirrorDownloadUrl(targetVersion, "SHA256SUMS.txt.sig");
                        if (isTrustedMirrorDownloadUrl(mirrorSigUrl) &&
                            fetchSmallHttpsText(mirrorSigUrl, stopToken, m_requestMutex, m_activeDownloadRequest, sigBody) &&
                            !trimAscii(sigBody).empty()) {
                            authoritativeSigBody = std::move(sigBody);
                            (void)evaluateSigForBody(authoritativeSumsBody, authoritativeSigBody);
                        }
                    }
                    return;
                }
            }
        }

        // 2. 官方直连超时且启用 R2 镜像时：仅当镜像同时提供有效 Ed25519 签名的 SHA256SUMS.txt 才采信
        if (mirrorEnabledForChecksum && !targetVersion.empty() && !stopToken.stop_requested()) {
            const std::string mirrorSumsUrl = buildCandidateMirrorDownloadUrl(targetVersion, "SHA256SUMS.txt");
            const std::string mirrorSigUrl = buildCandidateMirrorDownloadUrl(targetVersion, "SHA256SUMS.txt.sig");
            std::string sumsBody;
            std::string sigBody;
            if (isTrustedMirrorDownloadUrl(mirrorSumsUrl) && isTrustedMirrorDownloadUrl(mirrorSigUrl) &&
                fetchSmallHttpsText(mirrorSumsUrl, stopToken, m_requestMutex, m_activeDownloadRequest, sumsBody) &&
                fetchSmallHttpsText(mirrorSigUrl, stopToken, m_requestMutex, m_activeDownloadRequest, sigBody)) {
                const std::string extracted = extractExpectedSha256ForAsset(sumsBody, assetName);
                if (!extracted.empty() && evaluateSigForBody(sumsBody, sigBody)) {
                    authoritativeSumsBody = std::move(sumsBody);
                    authoritativeSigBody = std::move(sigBody);
                    authoritativeExpectedSha256 = extracted;
                    checksumCheckedOnce = true;
                }
            }
        }
    };

    const bool mirrorEnabled = ConfigManager::instance().get<bool>(UpdateMirrorEnabledConfigKey, true);
    std::vector<DownloadSourceProbe> probes;
    if (mirrorEnabled &&
        isTrustedMirrorDownloadUrl(mirrorDownloadUrl) &&
        isOfficialGitHubDownloadUrl(officialDownloadUrl) &&
        !stopToken.stop_requested()) {
        DownloadSourceProbe mirrorProbe{}, officialProbe{};
        std::jthread mirrorProbeThread([&]() {
            mirrorProbe = probeDownloadUrl(
                mirrorDownloadUrl, /*isMirror=*/true, DownloadProbeTimeoutMs, stopToken);
        });
        std::jthread officialProbeThread([&]() {
            officialProbe = probeDownloadUrl(
                officialDownloadUrl, /*isMirror=*/false, DownloadProbeTimeoutMs, stopToken);
        });
        // Fetch the official checksum while both independent samples are in flight.
        ensureAuthoritativeChecksum();
        mirrorProbeThread.join();
        officialProbeThread.join();
        probes.push_back(std::move(mirrorProbe));
        probes.push_back(std::move(officialProbe));
    } else {
        ensureAuthoritativeChecksum();
    }

    for (auto& probe : probes) {
        if (expectedSize && probe.contentLength && probe.contentLength != expectedSize) probe.ok = false;
        LOG_INFO("UpdateChecker: probe source={} http={} elapsedMs={} bytesPerSecond={} usable={}",
                 probe.isMirror ? "mirror" : "github", probe.statusCode, probe.latencyMs, probe.bytesPerSecond, probe.ok);
    }
    auto candidates = rankDownloadCandidates(
        officialDownloadUrl, mirrorDownloadUrl, mirrorEnabled, probes);

    const std::filesystem::path updatesDir = getUpdatesDirectory();
    const std::wstring wAssetName = WinUtils::utf8ToWstring(assetName);
    const std::filesystem::path finalPath = updatesDir / wAssetName;
    const std::filesystem::path partPath = updatesDir / (wAssetName + L".part");

    bool ok = false;
    bool preservePartForResume = true;
    bool hitTerminalFailure = false;
    std::string errCode = "downloadFailed";
    std::string errDetail;
    std::string verifiedSourceLabel = "github";
    std::string verifiedTrustMode;

    // 预检熔断：若自动下载命中已记录的同版本 + 同 SHA-256 确定性验签失败，直接 0 流量熔断
    if (isAutoTriggered && !authoritativeExpectedSha256.empty()) {
        std::lock_guard stLock(m_stateMutex);
        if (!m_terminalFailVersion.empty() &&
            isSameVersionTag(targetVersion, m_terminalFailVersion) &&
            m_terminalFailSha256 == authoritativeExpectedSha256) {
            LOG_INFO("UpdateChecker: short-circuiting repeat download for terminal failure (version={}, sha256={}..., detail={})",
                     targetVersion, authoritativeExpectedSha256.substr(0, 12), m_terminalFailDetail);
            hitTerminalFailure = true;
            errCode = m_terminalFailError.empty() ? "signatureInvalid" : m_terminalFailError;
            errDetail = m_terminalFailDetail;
            candidates.clear();
        }
    }

    for (size_t candIdx = 0; candIdx < candidates.size() && !ok && !stopToken.stop_requested(); ++candIdx) {
        const auto candidate = candidates[candIdx];
        const char* sourceTag = candidate.isMirror ? "r2_mirror" : "github_official";
        const ParsedUrl parsed = crackHttpsUrl(candidate.url);
        if (!parsed.valid || !isTrustedReleaseDownloadUrl(candidate.url)) {
            continue;
        }

        const auto probeFor = [&](size_t index) -> const DownloadSourceProbe* {
            if (index < candidates.size()) {
                for (const auto& probe : probes) {
                    if (probe.ok && probe.url == candidates[index].url) return &probe;
                }
            }
            return nullptr;
        };
        const auto* current = probeFor(candIdx);
        // The fallback queued after a slow transfer is for hard failures only.
        const auto* alternate = candIdx == 0 ? probeFor(1) : nullptr;
        const bool reusePartial = candIdx > 0 && download::canReusePartial(
            preservePartForResume, !authoritativeExpectedSha256.empty(), expectedSize,
            current ? current->contentLength : 0);
        if (candIdx > 0 && !reusePartial) {
            std::error_code rmEc;
            std::filesystem::remove(partPath, rmEc);
            if (rmEc) {
                errCode = "diskWriteFailed";
                break;
            }
            if (!shadowSupersede) {
                std::lock_guard stLock(m_stateMutex);
                m_state.downloadedBytes = 0;
                m_state.progress = 0;
                broadcastStateLocked(false, false);
            }
        }

        const int maxInlineAttempts = candidate.isMirror ? 2 : 3;
        constexpr std::array<int, 2> kInlineBackoffMs = {2000, 5000};
        bool streamOk = false;
        bool switchedForSpeed = false;
        bool mixedSources = false;
        uint64_t candidateExpectedSize = expectedSize;
        preservePartForResume = true;
        errCode = "downloadFailed";

        for (int attempt = 1; attempt <= maxInlineAttempts && !streamOk && !stopToken.stop_requested(); ++attempt) {
            uint64_t resumeOffset = 0;
            {
                std::error_code sizeEc;
                if (std::filesystem::exists(partPath, sizeEc)) {
                    const uint64_t existingSize = std::filesystem::file_size(partPath, sizeEc);
                    if (!sizeEc && existingSize > 0 && existingSize <= MaxInstallerBytes) {
                        if (candidateExpectedSize > 0 && existingSize == candidateExpectedSize) {
                            streamOk = true;
                            break;
                        }
                        if (candidateExpectedSize == 0 || existingSize < candidateExpectedSize) {
                            resumeOffset = existingSize;
                        } else {
                            std::filesystem::remove(partPath, sizeEc);
                        }
                    } else if (!sizeEc && existingSize > MaxInstallerBytes) {
                        std::filesystem::remove(partPath, sizeEc);
                    }
                }
            }

            HINTERNET session = WinHttpOpen(
                L"Tools3000/1.0 (Update Downloader)", WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                WINHTTP_NO_PROXY_NAME, WINHTTP_NO_PROXY_BYPASS, 0);
            HINTERNET connection = nullptr;
            HINTERNET request = nullptr;
            bool registered = false;
            const char* failPhase = "session";
            DWORD lastWinErr = ERROR_SUCCESS;
            DWORD statusCode = 0;
            uint64_t written = resumeOffset;

            if (session) {
                WinHttpSetTimeouts(session, DownloadConnectTimeoutMs, DownloadConnectTimeoutMs,
                                   DownloadConnectTimeoutMs, alternate ? 10000 : DownloadReceiveTimeoutMs);
                DWORD redirectPolicy = WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP;
                WinHttpSetOption(session, WINHTTP_OPTION_REDIRECT_POLICY, &redirectPolicy, sizeof(redirectPolicy));
                failPhase = "connect";
                connection = WinHttpConnect(session, parsed.host.c_str(), parsed.port, 0);
                if (!connection) lastWinErr = GetLastError();
            } else {
                lastWinErr = GetLastError();
            }
            if (connection && !stopToken.stop_requested()) {
                failPhase = "openRequest";
                request = WinHttpOpenRequest(
                    connection, L"GET", parsed.path.c_str(), nullptr, WINHTTP_NO_REFERER,
                    WINHTTP_DEFAULT_ACCEPT_TYPES, WINHTTP_FLAG_SECURE);
                if (!request) lastWinErr = GetLastError();
            }
            if (request) {
                {
                    std::lock_guard lock(m_requestMutex);
                    if (!stopToken.stop_requested()) {
                        m_activeDownloadRequest = request;
                        registered = true;
                    }
                }
                std::wstring extraHeaders;
                if (resumeOffset > 0) {
                    extraHeaders = L"Range: bytes=" + std::to_wstring(resumeOffset) + L"-\r\n";
                }
                failPhase = "send";
                const bool sent = !stopToken.stop_requested() && WinHttpSendRequest(
                    request,
                    extraHeaders.empty() ? WINHTTP_NO_ADDITIONAL_HEADERS : extraHeaders.c_str(),
                    extraHeaders.empty() ? 0 : static_cast<DWORD>(extraHeaders.size()),
                    WINHTTP_NO_REQUEST_DATA, 0, 0, 0);
                if (!sent) {
                    lastWinErr = GetLastError();
                } else {
                    failPhase = "receive";
                    if (!WinHttpReceiveResponse(request, nullptr)) {
                        lastWinErr = GetLastError();
                    } else {
                        failPhase = "headers";
                        DWORD statusSize = sizeof(statusCode);
                        WinHttpQueryHeaders(request, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                                            WINHTTP_HEADER_NAME_BY_INDEX, &statusCode, &statusSize, WINHTTP_NO_HEADER_INDEX);

                        bool appendMode = false;
                        bool statusAcceptable = false;
                        if (statusCode == 206 && resumeOffset > 0) {
                            wchar_t crBuf[128] = {};
                            DWORD crSize = sizeof(crBuf);
                            if (WinHttpQueryHeaders(request, WINHTTP_QUERY_CONTENT_RANGE,
                                                    WINHTTP_HEADER_NAME_BY_INDEX, crBuf, &crSize, WINHTTP_NO_HEADER_INDEX)) {
                                uint64_t crStart = 0, crEnd = 0, crTotal = 0;
                                const std::string crUtf8 = WinUtils::wstringToUtf8(std::wstring(crBuf));
                                if (parseContentRangeHeader(crUtf8, crStart, crEnd, crTotal) &&
                                    crTotal <= MaxInstallerBytes && download::matchesResumeRange(
                                        resumeOffset, candidateExpectedSize, crStart, crEnd, crTotal)) {
                                    candidateExpectedSize = crTotal;
                                    appendMode = true;
                                    statusAcceptable = true;
                                }
                            }
                            if (!statusAcceptable) {
                                std::error_code rmEc;
                                std::filesystem::remove(partPath, rmEc);
                                resumeOffset = 0;
                            }
                        } else if (statusCode == 200) {
                            wchar_t clBuf[64] = {};
                            DWORD clSize = sizeof(clBuf);
                            bool lengthMatches = true;
                            if (WinHttpQueryHeaders(request, WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_HEADER_NAME_BY_INDEX,
                                                    clBuf, &clSize, WINHTTP_NO_HEADER_INDEX)) {
                                try {
                                    const uint64_t headerLen = std::stoull(std::wstring(clBuf));
                                    lengthMatches = headerLen > 0 && (!candidateExpectedSize || candidateExpectedSize == headerLen);
                                    if (lengthMatches) candidateExpectedSize = headerLen;
                                } catch (...) {
                                    lengthMatches = false;
                                }
                            }
                            // A server may ignore Range. Validate before truncating the existing prefix.
                            if (lengthMatches) {
                                resumeOffset = 0;
                                written = 0;
                                statusAcceptable = candidateExpectedSize <= MaxInstallerBytes;
                            } else {
                                failPhase = "contentLengthMismatch";
                            }
                        } else if (statusCode == 416) {
                            std::error_code rmEc;
                            std::filesystem::remove(partPath, rmEc);
                            resumeOffset = 0;
                        }

                        if (statusAcceptable) {
                            failPhase = "fileOpen";
                            const std::ios::openmode mode = std::ios::binary |
                                (appendMode ? (std::ios::out | std::ios::app) : (std::ios::out | std::ios::trunc));
                            std::ofstream outFile(partPath, mode);
                            if (outFile) {
                                mixedSources = reusePartial && appendMode;
                                std::array<char, 65536> buf{};
                                auto lastEmit = std::chrono::steady_clock::now();
                                const auto started = lastEmit;
                                download::SpeedMonitor speed;
                                bool writeOk = true;
                                failPhase = "read";

                                while (!stopToken.stop_requested()) {
                                    DWORD avail = 0;
                                    if (!WinHttpQueryDataAvailable(request, &avail)) {
                                        lastWinErr = GetLastError();
                                        writeOk = false;
                                        break;
                                    }
                                    if (avail == 0) break;
                                    const DWORD chunk = (std::min)(avail, static_cast<DWORD>(buf.size()));
                                    DWORD got = 0;
                                    if (!WinHttpReadData(request, buf.data(), chunk, &got)) {
                                        lastWinErr = GetLastError();
                                        writeOk = false;
                                        break;
                                    }
                                    if (got == 0) break;
                                    if (written + got > MaxInstallerBytes ||
                                        (candidateExpectedSize && written + got > candidateExpectedSize)) {
                                        writeOk = false;
                                        preservePartForResume = false;
                                        errCode = "fileTooLarge";
                                        break;
                                    }
                                    outFile.write(buf.data(), static_cast<std::streamsize>(got));
                                    if (!outFile) {
                                        writeOk = false;
                                        errCode = "diskWriteFailed";
                                        break;
                                    }
                                    written += got;
                                    const auto nowTick = std::chrono::steady_clock::now();
                                    if (alternate && candidateExpectedSize && speed.shouldSwitch(
                                            std::chrono::duration_cast<std::chrono::milliseconds>(nowTick - started).count(),
                                            written - resumeOffset, candidateExpectedSize - written, alternate->bytesPerSecond)) {
                                        switchedForSpeed = true;
                                        failPhase = "slowTransfer";
                                        writeOk = false;
                                        break;
                                    }
                                    if (!shadowSupersede &&
                                        std::chrono::duration_cast<std::chrono::milliseconds>(nowTick - lastEmit).count() >= 250) {
                                        lastEmit = nowTick;
                                        const int pct = (candidateExpectedSize > 0)
                                            ? std::clamp(static_cast<int>((written * 100ULL) / candidateExpectedSize), 0, 99)
                                            : 0;
                                        std::lock_guard stLock(m_stateMutex);
                                        m_state.assetSize = candidateExpectedSize;
                                        m_state.downloadedBytes = written;
                                        m_state.progress = pct;
                                        broadcastStateLocked(false, false);
                                    }
                                }
                                outFile.flush();
                                outFile.close();
                                if (!outFile) {
                                    writeOk = false;
                                    errCode = "diskWriteFailed";
                                    preservePartForResume = false;
                                }

                                if (writeOk && !stopToken.stop_requested() && written > 0 &&
                                    (candidateExpectedSize == 0 || written == candidateExpectedSize)) {
                                    streamOk = true;
                                } else if (writeOk && candidateExpectedSize > 0 && written != candidateExpectedSize) {
                                    failPhase = "truncated";
                                }
                            } else {
                                errCode = "diskWriteFailed";
                            }
                        } else if (candidateExpectedSize > MaxInstallerBytes) {
                            preservePartForResume = false;
                            errCode = "fileTooLarge";
                        }
                    }
                }
            }
            bool closedExternally = false;
            {
                std::lock_guard lock(m_requestMutex);
                if (registered) {
                    if (m_activeDownloadRequest == request) m_activeDownloadRequest = nullptr;
                    else closedExternally = true;
                }
            }
            if (request && !closedExternally) WinHttpCloseHandle(request);
            if (connection) WinHttpCloseHandle(connection);
            if (session) WinHttpCloseHandle(session);

            if (!streamOk && !stopToken.stop_requested()) {
                LOG_WARN(
                    "UpdateChecker: download attempt {}/{} failed (source={}, asset={}, phase={}, http={}, winErr={}, written={}/{})",
                    attempt, maxInlineAttempts, sourceTag, assetName, failPhase, statusCode, lastWinErr, written, candidateExpectedSize);
                if (errCode == "fileTooLarge" || errCode == "diskWriteFailed") {
                    break;
                }
                if (alternate && (switchedForSpeed || lastWinErr == ERROR_WINHTTP_TIMEOUT)) {
                    switchedForSpeed = true;
                    break;
                }
                if (candidate.isMirror && (statusCode == 404 || statusCode == 403)) {
                    // 镜像尚未同步或返回权限拒绝，立即切回官方源无需空等退避
                    break;
                }
                if (attempt < maxInlineAttempts) {
                    if (!sleepInterruptibleMs(kInlineBackoffMs[static_cast<size_t>(attempt - 1)], stopToken)) {
                        break;
                    }
                }
            }
        }

        if (streamOk && !stopToken.stop_requested()) {
            ensureAuthoritativeChecksum();
            const std::string lowAsset = toLowerAscii(assetName);
            const bool isZipAsset = lowAsset.ends_with(".zip");
            // 零信任铁律：从 R2 镜像下载的无签名 .zip 若缺失官方 SHA256SUMS.txt 哈希，绝不放行，自动回退官方 GitHub
            if (candidate.isMirror && isZipAsset && authoritativeExpectedSha256.empty()) {
                LOG_WARN("UpdateChecker: mirror zip download lacks authoritative official SHA-256 ({}), cleaning partial file and falling back",
                         assetName);
                std::error_code rmEc;
                std::filesystem::remove(partPath, rmEc);
                preservePartForResume = false;
                errCode = "checksumUnavailable";
                continue;
            }

            std::string verifyFailReason;
            std::string verifyDetail;
            bool verifyTerminal = false;
            std::string trustMode;
            const bool requireSignature = candidate.isMirror || isProductionPingBuild();
            if (verifyDownloadedAssetWithPolicy(
                    partPath, assetName, authoritativeExpectedSha256, requireSignature,
                    ed25519SigPresent, ed25519SigValid, ed25519FailReason,
                    verifyFailReason, verifyDetail, verifyTerminal, &trustMode)) {
                ok = true;
                verifiedSourceLabel = sourceTag;
                verifiedTrustMode = trustMode;
                break;
            }

            LOG_WARN("UpdateChecker: integrity verification failed (source={}, asset={}, reason={}, detail={}, terminal={}), cleaning partial file",
                     sourceTag, assetName, verifyFailReason, verifyDetail, verifyTerminal);
            std::error_code rmEc;
            std::filesystem::remove(partPath, rmEc);
            preservePartForResume = false;
            errCode = verifyFailReason.empty() ? "checksumMismatch" : verifyFailReason;
            errDetail = verifyDetail;
            if (verifyTerminal && isTerminalUpdateFailure(errCode, errDetail)) {
                // 确定性策略/签名拒绝：同一 SHA-256 换任何下载源都必然再次失败，立即熔断零浪费带宽
                hitTerminalFailure = true;
                break;
            }
            // A bad prefix from the first source must not disqualify the second.
            if (mixedSources && candIdx == 1) {
                candidates.resize(candIdx + 1);
                candidates.push_back(candidate);
            }
        } else if (errCode == "diskWriteFailed") {
            break;
        } else if (switchedForSpeed && candIdx == 0) {
            // One last fallback if the initially faster alternative stops working.
            candidates.push_back(candidate);
        }
    }

    std::error_code ec;
    if (ok && !stopToken.stop_requested()) {
        std::filesystem::remove(finalPath, ec);
        std::filesystem::rename(partPath, finalPath, ec);
        if (ec) {
            ok = false;
            errCode = "diskRenameFailed";
        } else {
            cleanupOldUpdateFiles(updatesDir, wAssetName);
        }
    }
    if (!ok && !preservePartForResume) {
        std::filesystem::remove(partPath, ec);
    }

    std::function<void(uint32_t)> retryScheduler;
    uint32_t nextRetryDelayMs = 0;
    if (!stopToken.stop_requested()) {
        std::lock_guard stLock(m_stateMutex);
        if (ok) {
            m_autoDownloadFailures = 0;
            m_nextAutoDownloadRetryUnix = 0;
            m_terminalFailVersion.clear();
            m_terminalFailSha256.clear();
            m_terminalFailError.clear();
            m_terminalFailDetail.clear();
            if (shadowSupersede && !shadowCandidate.latestVersion.empty()) {
                m_state = shadowCandidate;
            }
            m_shadowPendingRelease.reset();
            m_state.status = "readyToInstall";
            m_state.downloadedBytes = std::filesystem::file_size(finalPath, ec);
            m_state.progress = 100;
            m_state.downloadedFilePath = WinUtils::wstringToUtf8(finalPath.wstring());
            m_state.error.clear();
            m_state.verificationDetail.clear();
            m_state.manualUpgradeRecommended = false;
            m_state.blockedLatestVersion.clear();
            m_state.blockedLatestReleaseUrl.clear();
            LOG_INFO("UpdateChecker: update package verified and ready (asset={}, source={}, trustMode={}, shadow={})",
                     assetName, verifiedSourceLabel, verifiedTrustMode, shadowSupersede);
            broadcastStateLocked(shadowSupersede, /*emitToast=*/true);
        } else {
            if (hitTerminalFailure) {
                m_terminalFailVersion = targetVersion;
                m_terminalFailSha256 = authoritativeExpectedSha256;
                m_terminalFailError = errCode;
                m_terminalFailDetail = errDetail;
            }
            if (!shadowSupersede) {
                m_state.status = "available";
                m_state.progress = 0;
                m_state.downloadedBytes = 0;
                m_state.error = errCode;
                m_state.verificationDetail = errDetail;
                m_state.manualUpgradeRecommended = hitTerminalFailure;
            } else if (hitTerminalFailure) {
                // 诚实透明告知：本地虽有已就绪旧版，但最新正式版触发了确定性验签熔断，不再静默吞错误导用户以为只有旧版
                m_state.blockedLatestVersion = targetVersion;
                m_state.blockedLatestReleaseUrl = shadowCandidate.releaseUrl;
                m_state.verificationDetail = errDetail;
                m_state.manualUpgradeRecommended = true;
                m_shadowPendingRelease.reset();
                broadcastStateLocked(false, false);
            }
            if (isAutoTriggered && !hitTerminalFailure) {
                if (m_downloadRetryVersion != targetVersion) {
                    m_downloadRetryVersion = targetVersion;
                    m_autoDownloadFailures = 0;
                }
                ++m_autoDownloadFailures;
                const int64_t delaySec = computeDownloadRetryDelaySeconds(m_autoDownloadFailures);
                m_nextAutoDownloadRetryUnix = unixNow() + delaySec;
                if (m_autoDownloadFailures < MaxAutoDownloadRetries && m_scheduleRetryCallback) {
                    retryScheduler = m_scheduleRetryCallback;
                    nextRetryDelayMs = static_cast<uint32_t>(delaySec * 1000LL);
                }
                LOG_WARN(
                    "UpdateChecker: auto-download failed (err={}, failure={}/{}, nextRetrySec={}, shadow={})",
                    errCode, m_autoDownloadFailures, MaxAutoDownloadRetries,
                    m_autoDownloadFailures < MaxAutoDownloadRetries ? delaySec : 0, shadowSupersede);
            } else if (hitTerminalFailure) {
                LOG_WARN(
                    "UpdateChecker: halted repeat downloads after terminal verification failure (version={}, err={}, detail={}, shadow={})",
                    targetVersion, errCode, errDetail, shadowSupersede);
            } else {
                LOG_WARN("UpdateChecker: update download failed ({})", errCode);
            }
            if (!shadowSupersede) {
                broadcastStateLocked(false, false);
            }
        }
    }

    if (retryScheduler && nextRetryDelayMs > 0 && !stopToken.stop_requested()) {
        retryScheduler(nextRetryDelayMs);
    }
}

ChangelogLaunchDecision UpdateChecker::evaluateChangelogOnStartup(
    std::string_view currentVersion,
    std::string_view lastSeenVersion,
    bool showChangelogOnUpdate) {
    ChangelogLaunchDecision decision{};
    const std::string cur = extractVersionString(std::string(currentVersion));
    const std::string seen = extractVersionString(std::string(lastSeenVersion));
    decision.currentVersion = cur.empty() ? trimAscii(currentVersion) : cur;

    // 1. 全新安装或首次记录基线：静默锚定当前版本，绝不打扰首次使用体验
    if (seen.empty()) {
        decision.shouldPersistCurrentVersion = !decision.currentVersion.empty();
        decision.shouldShow = false;
        return decision;
    }

    // 2. 检测到真实版本升级（支持跨多版迁移，如 1.4.11 -> 1.4.15）
    if (isNewerVersion(decision.currentVersion, seen)) {
        decision.previousVersion = seen;
        if (showChangelogOnUpdate) {
            decision.shouldShow = true;
        } else {
            // 用户主动关闭了更新后自动展示：同步静默推进已读基线，避免日后重新打开开关时弹出陈旧迁移提示
            decision.shouldShow = false;
            decision.shouldPersistCurrentVersion = !decision.currentVersion.empty();
        }
        return decision;
    }

    // 3. 同版本重启或降级回滚：静默不弹
    decision.shouldShow = false;
    return decision;
}

void UpdateChecker::ensureFirstSeenTimestampInitialized() {
    auto& cfg = ConfigManager::instance();
    const int64_t existing = cfg.get<int64_t>(FirstSeenUnixConfigKey, 0);
    if (existing > 0) {
        return;
    }
    const int64_t now = unixNow();
    if (now <= 0) {
        return;
    }
    // 严格基于本机 config.json 真实创建时间锚定首次安装时间：
    // 既让真实安装超过 72h 的老用户升级后自然通过稳态门控，又彻底杜绝「昨天刚新装、今天升级」的用户
    // 凭借旧版字段跳过 72h 门控提前上报出厂默认模块开关。
    const int64_t configCreatedUnix = readFileCreationUnixSeconds(cfg.configFilePath());
    const int64_t anchor = resolveInitialFirstSeenUnix(now, configCreatedUnix);
    if (anchor > 0) {
        cfg.set<int64_t>(FirstSeenUnixConfigKey, anchor);
    }
}

void UpdateChecker::initializeStartupChangelogState() {
    // 必须在持久化 LastSeenVersionConfigKey 之前先初始化首次安装时间戳，
    // 防止全新安装被误判为已存在历史版本的老用户而跳过 72h 稳态门控。
    ensureFirstSeenTimestampInitialized();

    auto& cfg = ConfigManager::instance();
    const std::string lastSeen = cfg.get<std::string>(LastSeenVersionConfigKey, "");
    const bool showOnUpdate = cfg.get<bool>(ShowChangelogOnUpdateConfigKey, true);
    const ChangelogLaunchDecision decision =
        evaluateChangelogOnStartup(currentVersion(), lastSeen, showOnUpdate);

    if (!lastSeen.empty() && shouldCreatePreUpgradeBackup(lastSeen, currentVersion())) {
        (void)ensurePreUpgradeSafetyBackup(WinUtils::getAppDataDirectory(), lastSeen, currentVersion());
    }

    if (decision.shouldPersistCurrentVersion && !decision.currentVersion.empty()) {
        cfg.set<std::string>(LastSeenVersionConfigKey, decision.currentVersion);
    }

    std::lock_guard stLock(m_stateMutex);
    m_pendingUpgradeChangelog = decision.shouldShow;
    m_changelogPreviousVersion = decision.shouldShow ? decision.previousVersion : std::string{};
    if (decision.shouldShow) {
        LOG_INFO("UpdateChecker: detected upgrade from {} to {}, What's New ready",
                 decision.previousVersion, decision.currentVersion);
    }
}

const char* UpdateChecker::currentVersion() noexcept {
    return tools3000::version::string();
}

std::string UpdateChecker::getChangelogStateJsonString() const {
    auto& cfg = ConfigManager::instance();
    const bool showOnUpdate = cfg.get<bool>(ShowChangelogOnUpdateConfigKey, true);
    const std::string lastSeen = cfg.get<std::string>(LastSeenVersionConfigKey, "");
    bool pending = false;
    std::string previousVersion;
    {
        std::lock_guard stLock(m_stateMutex);
        pending = m_pendingUpgradeChangelog;
        previousVersion = m_changelogPreviousVersion;
    }
    const std::string cur = extractVersionString(std::string(currentVersion()));
    json payload = {
        {"currentVersion", cur.empty() ? std::string(currentVersion()) : cur},
        {"previousVersion", previousVersion},
        {"lastSeenVersion", lastSeen},
        {"shouldShow", pending && showOnUpdate},
        {"showChangelogOnUpdate", showOnUpdate},
    };
    return payload.dump();
}

bool UpdateChecker::markChangelogSeen() {
    const std::string cur = extractVersionString(std::string(currentVersion()));
    const std::string targetVer = cur.empty() ? std::string(currentVersion()) : cur;
    {
        std::lock_guard stLock(m_stateMutex);
        m_pendingUpgradeChangelog = false;
        m_changelogPreviousVersion.clear();
    }
    return ConfigManager::instance().set<std::string>(LastSeenVersionConfigKey, targetVer);
}

bool UpdateChecker::hasPendingUpgradeChangelog() const {
    std::lock_guard stLock(m_stateMutex);
    return m_pendingUpgradeChangelog;
}

void UpdateChecker::shutdown() {
    m_stopping = true;
    std::jthread worker;
    std::jthread dlWorker;
    {
        std::lock_guard lock(m_workerMutex);
        if (m_worker.joinable()) {
            m_worker.request_stop();
            worker = std::move(m_worker);
        }
        if (m_downloadWorker.joinable()) {
            m_downloadWorker.request_stop();
            dlWorker = std::move(m_downloadWorker);
        }
    }
    {
        std::lock_guard lock(m_requestMutex);
        if (m_activeRequest) {
            WinHttpCloseHandle(static_cast<HINTERNET>(m_activeRequest));
            m_activeRequest = nullptr;
        }
        if (m_activeDownloadRequest) {
            WinHttpCloseHandle(static_cast<HINTERNET>(m_activeDownloadRequest));
            m_activeDownloadRequest = nullptr;
        }
    }
    if (worker.joinable()) worker.join();
    if (dlWorker.joinable()) dlWorker.join();
    {
        std::lock_guard stLock(m_stateMutex);
        m_exitForUpdateCallback = nullptr;
        m_scheduleRetryCallback = nullptr;
    }
    m_busy = false;
    m_downloading = false;
    m_launchingInstaller = false;
}

UpdateChecker::~UpdateChecker() {
    shutdown();
}

UtcCalendarBuckets UpdateChecker::computeUtcCalendarBuckets(int64_t unixSeconds) {
    UtcCalendarBuckets out{};
    if (unixSeconds <= 0) return out;
    const __time64_t rawTime = static_cast<__time64_t>(unixSeconds);
    std::tm utcTm{};
    if (_gmtime64_s(&utcTm, &rawTime) != 0) return out;

    const int year = utcTm.tm_year + 1900;
    const int month = utcTm.tm_mon + 1;
    const int mday = utcTm.tm_mday;

    char buf[32]{};
    std::snprintf(buf, sizeof(buf), "%04d-%02d-%02d", year, month, mday);
    out.day = buf;
    std::snprintf(buf, sizeof(buf), "%04d-%02d", year, month);
    out.month = buf;

    // 严格 ISO-8601 周算法（对齐服务端 Worker：以所在周的周四所属公历年份定 ISO 年与周序号）
    const int isoDow = (utcTm.tm_wday == 0) ? 7 : utcTm.tm_wday; // Mon=1 .. Sun=7
    const __time64_t thursdayTime = rawTime + static_cast<__time64_t>(4 - isoDow) * 86400;
    std::tm thuTm{};
    if (_gmtime64_s(&thuTm, &thursdayTime) == 0) {
        const int isoYear = thuTm.tm_year + 1900;
        const int isoWeek = (thuTm.tm_yday / 7) + 1;
        std::snprintf(buf, sizeof(buf), "%04d-W%02d", isoYear, isoWeek);
        out.week = buf;
    }
    return out;
}

std::string UpdateChecker::detectDistributionChannel(
    const std::filesystem::path& exeDir,
    bool isPortable) {
    std::string lower = toLowerAscii(WinUtils::pathToUtf8(exeDir));
    std::replace(lower.begin(), lower.end(), '/', '\\');
    if (lower.find("\\scoop\\apps\\") != std::string::npos) {
        return "scoop";
    }
    if (lower.find("\\winget\\packages\\") != std::string::npos) {
        return "winget";
    }
    return isPortable ? "portable" : "setup";
}

std::string UpdateChecker::normalizeGatewayLangCode(std::string_view rawLangTag) {
    // 遇到自定义扩展语种 ("custom:<id>") 时，解析其 baseLocale 官方基线标签再归入 16 官方白名单，
    // 绝对杜绝自定义包 ID 或名称泄露至遥测查询串 (零 PII)。
    std::string effectiveRaw = trimAscii(rawLangTag);
    if (UiI18n::isCustomLanguageSetting(effectiveRaw)) {
        effectiveRaw = UiI18n::resolveBaseLanguageTagForSetting(effectiveRaw);
    }
    std::string low = toLowerAscii(effectiveRaw);
    std::replace(low.begin(), low.end(), '_', '-');
    const size_t dash = low.find('-');
    const std::string_view primary = (dash == std::string::npos) ? std::string_view(low) : std::string_view(low).substr(0, dash);
    if (primary == "zh") {
        if (low.find("tw") != std::string::npos ||
            low.find("hk") != std::string::npos ||
            low.find("mo") != std::string::npos ||
            low.find("hant") != std::string::npos) {
            return "zh-tw";
        }
        return "zh";
    }
    if (primary == "ja") return "ja";
    if (primary == "ko") return "ko";
    if (primary == "ru") return "ru";
    if (primary == "pt") return "pt-br";
    if (primary == "es") return "es";
    if (primary == "de") return "de";
    if (primary == "fr") return "fr";
    if (primary == "pl") return "pl";
    if (primary == "tr") return "tr";
    if (primary == "vi") return "vi";
    if (primary == "it") return "it";
    if (primary == "id" || primary == "in") return "id";
    if (primary == "ar") return "ar";
    return "en";
}

GatewayPingSpec UpdateChecker::buildGatewayLatestRequest(
    std::string_view currentVersion,
    std::string_view arch,
    std::string_view osClass,
    std::string_view uiLang,
    std::string_view pkgChannel,
    bool allowAnonymousPing,
    const UtcCalendarBuckets& todayBuckets,
    std::string_view lastPingDay,
    std::string_view lastPingWeek,
    std::string_view lastPingMonth,
    std::string_view lastPingDayVersion,
    std::string_view osPrimaryLang) {
    GatewayPingSpec spec{};
    if (!allowAnonymousPing) {
        spec.queryPath = "/v1/latest";
        return spec;
    }

    const std::string ver = parseStrictSemVerString(currentVersion);
    if (ver.empty()) {
        spec.queryPath = "/v1/latest";
        return spec;
    }

    const std::string safeArch = (arch == "arm64") ? "arm64" : "x64";
    const std::string normOs = toLowerAscii(trimAscii(osClass));
    const std::string safeOs = isValidGatewayOsClass(normOs) ? normOs : "w10";
    const std::string safeLang = normalizeGatewayLangCode(uiLang);
    std::string safePkg = "setup";
    if (pkgChannel == "portable" || pkgChannel == "scoop" || pkgChannel == "winget") {
        safePkg = std::string(pkgChannel);
    }

    spec.countDay = !todayBuckets.day.empty() && (todayBuckets.day != lastPingDay);
    spec.countWeek = !todayBuckets.week.empty() && (todayBuckets.week != lastPingWeek);
    spec.countMonth = !todayBuckets.month.empty() && (todayBuckets.month != lastPingMonth);

    // 同 UTC 日内发生版本升级（d=0 但版本变化）：携带无状态净迁移标记 vu=1&pv=<oldVer>
    // 服务端仅原子递减旧版日活桶并递增新版日活桶，绝不重复加 DAU、不存设备 ID 或迁移对
    if (!spec.countDay && !todayBuckets.day.empty() && todayBuckets.day == lastPingDay) {
        const std::string prevVer = parseStrictSemVerString(lastPingDayVersion);
        if (!prevVer.empty() && prevVer != ver) {
            spec.countVersionUpgrade = true;
            spec.previousDayVersion = prevVer;
        }
    }

    spec.queryPath = "/v1/latest?v=" + ver +
                     "&a=" + safeArch +
                     "&o=" + safeOs +
                     "&l=" + safeLang +
                     "&p=" + safePkg +
                     "&d=" + (spec.countDay ? "1" : "0") +
                     "&w=" + (spec.countWeek ? "1" : "0") +
                     "&m=" + (spec.countMonth ? "1" : "0");
    // 数据最小化：仅在当月首次计数 (m=1) 时附带粗粒度 OS 主语系桶，同月后续日常请求 (m=0) 零附带
    if (spec.countMonth && !osPrimaryLang.empty()) {
        spec.queryPath += "&ol=" + UiI18n::normalizeOsPrimaryLangBucket(osPrimaryLang);
    }
    if (spec.countVersionUpgrade) {
        spec.queryPath += "&vu=1&pv=" + spec.previousDayVersion;
    }
    return spec;
}

bool UpdateChecker::isTrustedGatewayReleasePayload(std::string_view jsonBody) {
    if (jsonBody.empty() || jsonBody.size() > MaxResponseBytes) {
        return false;
    }
    try {
        const auto doc = json::parse(jsonBody);
        if (!doc.is_object()) return false;
        if (doc.value("gateway", "") != "tools3000-api") return false;

        const std::string tagName = doc.value("tag_name", "");
        if (parseStrictSemVerString(tagName).empty()) return false;

        const std::string htmlUrl = toLowerAscii(trimAscii(doc.value("html_url", "")));
        if (!htmlUrl.starts_with("https://github.com/yuan278501381/tools3000/releases")) {
            return false;
        }

        const std::string mirrorOrigin = toLowerAscii(trimAscii(doc.value("mirror_origin", "")));
        if (!mirrorOrigin.empty() && mirrorOrigin != MirrorPublicOrigin) {
            return false;
        }

        if (doc.contains("assets")) {
            if (!doc["assets"].is_array()) return false;
            for (const auto& asset : doc["assets"]) {
                if (!asset.is_object()) return false;
                const std::string dlUrl = asset.value("browser_download_url", "");
                if (!dlUrl.empty() && !isOfficialGitHubDownloadUrl(dlUrl)) {
                    return false;
                }
                const std::string mirrorUrl = asset.value("mirror_download_url", "");
                if (!mirrorUrl.empty() && !isTrustedMirrorDownloadUrl(mirrorUrl)) {
                    return false;
                }
            }
        }
        return true;
    } catch (...) {
        return false;
    }
}

std::string UpdateChecker::classifyWindowsOsClass(
    uint32_t major,
    uint32_t build,
    bool isWorkstation,
    std::string_view productName) {
    if (!isWorkstation) {
        return "ws";
    }
    if (major >= 12 && major <= 29) {
        return "w" + std::to_string(major);
    }
    // 前瞻兼容未来 Windows 12+（即便内核延续 Major=10，只更新 ProductName 为 "Windows 12 ..."）
    if (!productName.empty()) {
        const std::string low = toLowerAscii(trimAscii(productName));
        const size_t pos = low.find("windows ");
        if (pos != std::string::npos) {
            size_t idx = pos + 8;
            while (idx < low.size() && low[idx] == ' ') ++idx;
            if (idx + 1 < low.size() &&
                std::isdigit(static_cast<unsigned char>(low[idx])) &&
                std::isdigit(static_cast<unsigned char>(low[idx + 1]))) {
                const int parsed = (low[idx] - '0') * 10 + (low[idx + 1] - '0');
                const bool boundaryOk = (idx + 2 == low.size()) ||
                    !std::isdigit(static_cast<unsigned char>(low[idx + 2]));
                if (boundaryOk && parsed >= 12 && parsed <= 29) {
                    return "w" + std::to_string(parsed);
                }
            }
        }
    }
    if (major >= 11 || build >= 22000) {
        return "w11";
    }
    return "w10";
}

bool UpdateChecker::isValidGatewayOsClass(std::string_view osClass) noexcept {
    if (osClass == "ws") return true;
    if (osClass.size() != 3 || osClass[0] != 'w') return false;
    if (!std::isdigit(static_cast<unsigned char>(osClass[1])) ||
        !std::isdigit(static_cast<unsigned char>(osClass[2]))) {
        return false;
    }
    const int ver = (osClass[1] - '0') * 10 + (osClass[2] - '0');
    return ver >= 10 && ver <= 29;
}

bool UpdateChecker::parseServerUtcBucketsHeader(
    std::string_view headerValue,
    UtcCalendarBuckets& outBuckets) {
    const std::string clean = trimAscii(headerValue);
    const size_t c1 = clean.find(',');
    if (c1 == std::string::npos) return false;
    const size_t c2 = clean.find(',', c1 + 1);
    if (c2 == std::string::npos || clean.find(',', c2 + 1) != std::string::npos) return false;

    const std::string day = trimAscii(std::string_view(clean).substr(0, c1));
    const std::string week = trimAscii(std::string_view(clean).substr(c1 + 1, c2 - c1 - 1));
    const std::string month = trimAscii(std::string_view(clean).substr(c2 + 1));

    if (day.size() != 10 || day[4] != '-' || day[7] != '-') return false;
    if (week.size() != 8 || week[4] != '-' || week[5] != 'W') return false;
    if (month.size() != 7 || month[4] != '-') return false;

    outBuckets.day = day;
    outBuckets.week = week;
    outBuckets.month = month;
    return true;
}

bool UpdateChecker::isExcludedExternalOrVirtualBusType(uint32_t busType) noexcept {
    // 严格剔除外部可移动总线与虚拟磁盘总线，防止 Windows 将 USB 移动硬盘/VHDX 报告为 DRIVE_FIXED 污染统计
    return busType == BusType1394 ||
           busType == BusTypeUsb ||
           busType == BusTypeSd ||
           busType == BusTypeMmc ||
           busType == BusTypeVirtual ||
           busType == BusTypeFileBackedVirtual;
}

bool UpdateChecker::isDefiniteSsdBusType(uint32_t busType) noexcept {
    return busType == BusTypeNvme;
}

std::string UpdateChecker::classifyDiskTopology(bool hasSsd, bool hasHdd) {
    if (hasSsd && hasHdd) return "mix";
    if (hasSsd) return "ssd";
    if (hasHdd) return "hdd";
    return {};
}

std::string UpdateChecker::classifyMonitorCountBucket(int monitorCount) {
    if (monitorCount >= 3) return "3p";
    if (monitorCount == 2) return "2";
    return "1";
}

std::string UpdateChecker::classifyDpiScaleBucket(int maxDpiPercent) {
    if (maxDpiPercent >= 151) return "175p";
    if (maxDpiPercent >= 101) return "125_150";
    return "100";
}

std::string UpdateChecker::classifyRamBucket(uint64_t totalPhysBytes) {
    if (totalPhysBytes == 0) return {};
    constexpr uint64_t kGiB = 1024ULL * 1024ULL * 1024ULL;
    // 略放宽阈值（8.5 / 17 / 34 GiB）以容忍核显预留几百 MB 或标称容量差异
    if (totalPhysBytes <= (8ULL * kGiB + kGiB / 2ULL)) return "le8";
    if (totalPhysBytes <= (17ULL * kGiB)) return "16";
    if (totalPhysBytes <= (34ULL * kGiB)) return "32";
    return "gt32";
}

std::string UpdateChecker::classifyIndexScaleBucket(bool searchEnabled, uint64_t totalRecords) {
    if (!searchEnabled || totalRecords == 0) return "off";
    if (totalRecords < 500000ULL) return "lt500k";
    if (totalRecords < 2000000ULL) return "500k_2m";
    return "gt2m";
}

std::string UpdateChecker::normalizeOcrBackendBucket(std::string_view rawBackend) {
    const std::string low = toLowerAscii(trimAscii(rawBackend));
    if (low == "winml_gpu" || low == "winml_dml_gpu") return "winml_gpu";
    if (low == "winml_cpu") return "winml_cpu";
    if (low == "opencv" || low == "opencv_dnn_cpu") return "opencv";
    return "none";
}

bool UpdateChecker::isSteadyStateReached(int64_t nowUnix, int64_t firstSeenUnix) noexcept {
    if (firstSeenUnix <= 0 || nowUnix < firstSeenUnix) {
        return false;
    }
    return (nowUnix - firstSeenUnix) >= SteadyStateMinAgeSeconds;
}

int64_t UpdateChecker::steadyStateRemainingSeconds(int64_t nowUnix, int64_t firstSeenUnix) noexcept {
    if (firstSeenUnix <= 0 || nowUnix < firstSeenUnix) {
        return SteadyStateMinAgeSeconds;
    }
    const int64_t elapsed = nowUnix - firstSeenUnix;
    if (elapsed >= SteadyStateMinAgeSeconds) {
        return 0;
    }
    return SteadyStateMinAgeSeconds - elapsed;
}

int64_t UpdateChecker::resolveInitialFirstSeenUnix(int64_t nowUnix, int64_t configCreatedUnix) noexcept {
    if (nowUnix <= 0) {
        return 0;
    }
    // 拒绝 2020-01-01 之前的畸形/归零文件系统时间戳与超前于当前时间的异常时间戳
    constexpr int64_t kMinPlausibleFirstSeenUnix = 1577836800LL;
    if (configCreatedUnix >= kMinPlausibleFirstSeenUnix && configCreatedUnix <= nowUnix) {
        return configCreatedUnix;
    }
    return nowUnix;
}

std::string UpdateChecker::buildGatewayEnvRequest(
    const EnvInsightSnapshot& env,
    bool allowAnonymousPing) {
    if (!allowAnonymousPing) {
        return {};
    }
    std::string query;
    auto appendParam = [&query](std::string_view key, std::string_view val) {
        if (val.empty()) return;
        query += query.empty() ? "?" : "&";
        query += key;
        query += "=";
        query += val;
    };

    if (env.diskTopology == "ssd" || env.diskTopology == "hdd" || env.diskTopology == "mix") {
        appendParam("s", env.diskTopology);
    }
    if (env.monitorBucket == "1" || env.monitorBucket == "2" || env.monitorBucket == "3p") {
        appendParam("m", env.monitorBucket);
    }
    if (env.dpiBucket == "100" || env.dpiBucket == "125_150" || env.dpiBucket == "175p") {
        appendParam("dpi", env.dpiBucket);
    }
    if (env.ramBucket == "le8" || env.ramBucket == "16" || env.ramBucket == "32" || env.ramBucket == "gt32") {
        appendParam("ram", env.ramBucket);
    }
    const std::string safeTheme =
        (env.theme == "light" || env.theme == "dark") ? env.theme : "system";
    appendParam("th", safeTheme);
    appendParam("adm", env.elevated ? "1" : "0");

    if (query.empty()) {
        return {};
    }
    return "/v1/env" + query;
}

std::string UpdateChecker::buildGatewayModRequest(
    const ModInsightSnapshot& mod,
    bool allowAnonymousPing,
    bool catalogUpgradeOnly) {
    if (!allowAnonymousPing) {
        return {};
    }
    std::vector<std::string> cleanCodes;
    cleanCodes.reserve(mod.enabledModuleCodes.size());
    for (const auto& raw : mod.enabledModuleCodes) {
        const std::string low = toLowerAscii(trimAscii(raw));
        if (isWhitelistedModuleShortcode(low)) {
            cleanCodes.push_back(low);
        }
    }
    std::sort(cleanCodes.begin(), cleanCodes.end());
    cleanCodes.erase(std::unique(cleanCodes.begin(), cleanCodes.end()), cleanCodes.end());

    std::string joinedModules;
    for (size_t i = 0; i < cleanCodes.size(); ++i) {
        if (i > 0) joinedModules.push_back(',');
        joinedModules += cleanCodes[i];
    }

    const std::string safeOcr = normalizeOcrBackendBucket(mod.ocrBackend);
    std::string safeIdx = "off";
    if (mod.indexScale == "lt500k" || mod.indexScale == "500k_2m" || mod.indexScale == "gt2m") {
        safeIdx = mod.indexScale;
    }

    const int safeRev = (mod.catalogRev >= 1 && mod.catalogRev <= 99)
        ? mod.catalogRev
        : BuiltinModuleCatalogRev;

    std::string req = "/v1/mod?f=" + joinedModules +
                      "&ocr=" + safeOcr +
                      "&idx=" + safeIdx +
                      "&c=" + std::to_string(safeRev);
    if (catalogUpgradeOnly && safeRev >= 2) {
        req += "&cu=1";
    }
    return req;
}

std::string UpdateChecker::buildGatewayPrefRequest(
    const PrefInsightSnapshot& pref,
    bool allowAnonymousPing) {
    return buildPrefInsightPath(pref, allowAnonymousPing);
}

void UpdateChecker::sendDecoupledMonthlyInsights(
    std::stop_token stopToken,
    const UtcCalendarBuckets& todayBuckets) {
    if (stopToken.stop_requested() || !isProductionPingBuild() ||
        isAutomatedTestEnvironment() || todayBuckets.month.empty()) {
        return;
    }
    auto& cfg = ConfigManager::instance();
    if (!cfg.get<bool>(AnonymousUpdatePingConfigKey, true)) {
        return;
    }
    ensureFirstSeenTimestampInitialized();

    const std::string lastEnvMonth = cfg.get<std::string>(LastEnvPingMonthConfigKey, "");
    const bool needEnv = (lastEnvMonth != todayBuckets.month);

    const int64_t now = unixNow();
    const int64_t firstSeen = cfg.get<int64_t>(FirstSeenUnixConfigKey, 0);
    const std::string lastModMonth = cfg.get<std::string>(LastModPingMonthConfigKey, "");
    const int lastModCatalogRev = cfg.get<int>(LastModPingCatalogRevConfigKey, 0);
    const std::string lastPrefMonth = cfg.get<std::string>(LastPrefInsightMonthConfigKey, "");
    const bool steadyReached = isSteadyStateReached(now, firstSeen);
    const bool needFullMod = steadyReached && (lastModMonth != todayBuckets.month);
    const bool needCatalogUpgradeMod = steadyReached && !needFullMod &&
        (lastModMonth == todayBuckets.month) &&
        (lastModCatalogRev < BuiltinModuleCatalogRev) &&
        (BuiltinModuleCatalogRev >= 2);
    const bool needMod = needFullMod || needCatalogUpgradeMod;
    const bool needPref = steadyReached && (lastPrefMonth != todayBuckets.month);

    if (!needEnv && !needMod && !needPref) {
        return;
    }

    if (needEnv) {
        if (!sleepInterruptibleMs(EnvSlotStaggerDelayMs, stopToken)) return;
        const auto envSnap = collectLocalEnvSnapshot();
        const std::string envPath = buildGatewayEnvRequest(envSnap, /*allowAnonymousPing=*/true);
        if (!envPath.empty() && !stopToken.stop_requested()) {
            const auto res = fetchHttpsJsonGet(
                GatewayHost,
                WinUtils::utf8ToWstring(envPath),
                GatewayRequestHeaders,
                GatewayTimeoutMs,
                stopToken,
                m_requestMutex,
                m_activeRequest,
                GatewayInsightsUserAgent);
            if (res.statusCode == 200 && res.error.empty() && !stopToken.stop_requested()) {
                const std::string commitMonth = (res.hasServerBuckets && !res.serverBuckets.month.empty())
                    ? res.serverBuckets.month
                    : todayBuckets.month;
                cfg.set(LastEnvPingMonthConfigKey, commitMonth);
                (void)cfg.flush();
                LOG_INFO("UpdateChecker: sent decoupled monthly env bucket to gateway");
            }
        }
    }

    if (needMod && !stopToken.stop_requested()) {
        if (!sleepInterruptibleMs(ModSlotStaggerDelayMs, stopToken)) return;
        const auto modSnap = collectLocalModSnapshot();
        const std::string modPath = buildGatewayModRequest(
            modSnap, /*allowAnonymousPing=*/true, /*catalogUpgradeOnly=*/needCatalogUpgradeMod);
        if (!modPath.empty() && !stopToken.stop_requested()) {
            const auto res = fetchHttpsJsonGet(
                GatewayHost,
                WinUtils::utf8ToWstring(modPath),
                GatewayRequestHeaders,
                GatewayTimeoutMs,
                stopToken,
                m_requestMutex,
                m_activeRequest,
                GatewayInsightsUserAgent);
            if (res.statusCode == 200 && res.error.empty() && !stopToken.stop_requested()) {
                const std::string commitMonth = (res.hasServerBuckets && !res.serverBuckets.month.empty())
                    ? res.serverBuckets.month
                    : todayBuckets.month;
                cfg.set(LastModPingMonthConfigKey, commitMonth);
                cfg.set(LastModPingCatalogRevConfigKey, BuiltinModuleCatalogRev);
                (void)cfg.flush();
                LOG_INFO("UpdateChecker: sent decoupled monthly steady-state module bucket to gateway (catalogUpgradeOnly={})",
                         needCatalogUpgradeMod);
            }
        }
    }

    if (needPref && !stopToken.stop_requested()) {
        if (!sleepInterruptibleMs(PrefSlotStaggerDelayMs, stopToken)) return;
        const std::string prefPath = buildGatewayPrefRequest(
            collectLocalPrefInsightSnapshot(cfg), /*allowAnonymousPing=*/true);
        if (!prefPath.empty() && !stopToken.stop_requested()) {
            const auto res = fetchHttpsJsonGet(
                GatewayHost, WinUtils::utf8ToWstring(prefPath), GatewayRequestHeaders, GatewayTimeoutMs,
                stopToken, m_requestMutex, m_activeRequest, GatewayInsightsUserAgent);
            if (res.statusCode == 200 && res.error.empty() && !stopToken.stop_requested()) {
                const std::string commitMonth = (res.hasServerBuckets && !res.serverBuckets.month.empty())
                    ? res.serverBuckets.month : todayBuckets.month;
                cfg.set(LastPrefInsightMonthConfigKey, commitMonth);
                (void)cfg.flush();
                LOG_INFO("UpdateChecker: sent decoupled monthly steady-state pref bucket to gateway");
            }
        }
    }
}

std::string UpdateChecker::getPrivacyPingPreviewJsonString() const {
    const auto& cfg = ConfigManager::instance();
    const bool checkUpdatesEnabled = cfg.get<bool>("/general/checkUpdates", true);
    const bool anonymousPingEnabled = cfg.get<bool>(AnonymousUpdatePingConfigKey, true);
    const int64_t now = unixNow();
    const auto todayBuckets = computeUtcCalendarBuckets(now);

    const std::string lastDay = cfg.get<std::string>(LastPingDayConfigKey, "");
    const std::string lastDayVer = cfg.get<std::string>(LastPingDayVersionConfigKey, "");
    const std::string lastWeek = cfg.get<std::string>(LastPingWeekConfigKey, "");
    const std::string lastMonth = cfg.get<std::string>(LastPingMonthConfigKey, "");
    const std::string lastEnvMonth = cfg.get<std::string>(LastEnvPingMonthConfigKey, "");
    const std::string lastModMonth = cfg.get<std::string>(LastModPingMonthConfigKey, "");
    const int lastModCatalogRev = cfg.get<int>(LastModPingCatalogRevConfigKey, 0);
    const std::string lastPrefMonth = cfg.get<std::string>(LastPrefInsightMonthConfigKey, "");
    const int64_t firstSeen = cfg.get<int64_t>(FirstSeenUnixConfigKey, 0);
    const int64_t effectiveFirstSeen = (firstSeen > 0)
        ? firstSeen
        : resolveInitialFirstSeenUnix(now, readFileCreationUnixSeconds(cfg.configFilePath()));
    const bool effectiveSteadyReady = isSteadyStateReached(now, effectiveFirstSeen);
    const int64_t remainingSec = effectiveSteadyReady
        ? 0
        : steadyStateRemainingSeconds(now, effectiveFirstSeen);
    const int64_t remainingHours = (remainingSec + 3599) / 3600;

#if defined(_M_ARM64) || defined(__aarch64__)
    constexpr const char* kArchTag = "arm64";
#else
    constexpr const char* kArchTag = "x64";
#endif
    const bool isPortable = isRunningPortableMode();
    const std::string osClass = detectWindowsOsClass();
    const std::string langTag = normalizeGatewayLangCode(UiI18n::getEffectiveLanguageTag());
    const std::string osPrimaryLang = UiI18n::detectSystemOsPrimaryLangBucket();
    const std::string pkgChannel = detectDistributionChannel(WinUtils::getExeDirectory(), isPortable);

    const auto latestSpec = buildGatewayLatestRequest(
        currentVersion(), kArchTag, osClass, langTag, pkgChannel,
        anonymousPingEnabled, todayBuckets, lastDay, lastWeek, lastMonth, lastDayVer, osPrimaryLang);
    const std::string latestUrl = checkUpdatesEnabled
        ? (std::string(GatewayOrigin) + latestSpec.queryPath)
        : std::string{};

    const auto envSnap = collectLocalEnvSnapshot();
    const std::string envPath = buildGatewayEnvRequest(envSnap, checkUpdatesEnabled && anonymousPingEnabled);
    const std::string envUrl = envPath.empty() ? std::string{} : (std::string(GatewayOrigin) + envPath);

    const bool modCatalogUpgradePending =
        effectiveSteadyReady &&
        !todayBuckets.month.empty() &&
        lastModMonth == todayBuckets.month &&
        lastModCatalogRev < BuiltinModuleCatalogRev &&
        BuiltinModuleCatalogRev >= 2;
    const auto modSnap = collectLocalModSnapshot();
    const std::string modPath = buildGatewayModRequest(
        modSnap, checkUpdatesEnabled && anonymousPingEnabled, modCatalogUpgradePending);
    const std::string modUrl = modPath.empty() ? std::string{} : (std::string(GatewayOrigin) + modPath);

    const auto prefSnap = collectLocalPrefInsightSnapshot(cfg);
    const std::string prefPath = buildGatewayPrefRequest(prefSnap, checkUpdatesEnabled && anonymousPingEnabled);
    const std::string prefUrl = prefPath.empty() ? std::string{} : (std::string(GatewayOrigin) + prefPath);

    const json payload = {
        {"checkUpdatesEnabled", checkUpdatesEnabled},
        {"anonymousPingEnabled", anonymousPingEnabled},
        {"currentMonth", todayBuckets.month},
        {"steadyStateMinHours", static_cast<int>(SteadyStateMinAgeSeconds / 3600)},
        {"steadyStateReady", effectiveSteadyReady},
        {"steadyStateRemainingHours", remainingHours},
        {"slots", {
            {"latest", {
                {"active", checkUpdatesEnabled},
                {"endpoint", "/v1/latest"},
                {"url", latestUrl},
                {"parameterFree", !anonymousPingEnabled},
                {"osPrimaryLang", osPrimaryLang},
                {"sentDay", !todayBuckets.day.empty() && lastDay == todayBuckets.day},
                {"sentWeek", !todayBuckets.week.empty() && lastWeek == todayBuckets.week},
                {"sentMonth", !todayBuckets.month.empty() && lastMonth == todayBuckets.month},
            }},
            {"env", {
                {"active", checkUpdatesEnabled && anonymousPingEnabled},
                {"endpoint", "/v1/env"},
                {"url", envUrl},
                {"sentThisMonth", !todayBuckets.month.empty() && lastEnvMonth == todayBuckets.month},
                {"fields", {
                    {"s", envSnap.diskTopology},
                    {"m", envSnap.monitorBucket},
                    {"dpi", envSnap.dpiBucket},
                    {"ram", envSnap.ramBucket},
                    {"th", envSnap.theme},
                    {"adm", envSnap.elevated ? "1" : "0"},
                }},
            }},
            {"mod", {
                {"active", checkUpdatesEnabled && anonymousPingEnabled},
                {"endpoint", "/v1/mod"},
                {"url", modUrl},
                {"sentThisMonth", !todayBuckets.month.empty() && lastModMonth == todayBuckets.month},
                {"waitingSteadyState", !effectiveSteadyReady},
                {"remainingHours", remainingHours},
                {"fields", {
                    {"f", modSnap.enabledModuleCodes},
                    {"ocr", modSnap.ocrBackend},
                    {"idx", modSnap.indexScale},
                }},
            }},
            {"pref", buildPrefPreviewSlotJson(
                prefSnap, checkUpdatesEnabled && anonymousPingEnabled, prefUrl,
                !todayBuckets.month.empty() && lastPrefMonth == todayBuckets.month,
                !effectiveSteadyReady, remainingHours)},
        }},
    };
    return payload.dump(-1, ' ', false, json::error_handler_t::replace);
}

}  // namespace tools3000::core
