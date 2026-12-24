// ─────────────────────────────────────────────────────────────────────────────
// WinUtilsPaths.cpp — 路径寻址、便携模式探测、磁盘介质检测与 OS 页缓存预读
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/WinUtils.h"

#include <windows.h>
#include <aclapi.h>
#include <winioctl.h>
#include <shlobj.h>
#include <algorithm>
#include <array>
#include <atomic>
#include <cctype>
#include <chrono>
#include <condition_variable>
#include <cwctype>
#include <memory>
#include <mutex>
#include <string_view>
#include <system_error>
#include <thread>
#include <vector>
#include <winnetwk.h>

namespace tools3000::core {

std::filesystem::path WinUtils::getExePath() {
    std::vector<wchar_t> buffer(MAX_PATH, L'\0');
    while (buffer.size() <= 32768) {
        SetLastError(ERROR_SUCCESS);
        const DWORD copied = GetModuleFileNameW(
            nullptr, buffer.data(), static_cast<DWORD>(buffer.size()));
        if (copied == 0) {
            return {};
        }
        if (copied < buffer.size() - 1 && GetLastError() != ERROR_INSUFFICIENT_BUFFER) {
            return std::filesystem::path(std::wstring(buffer.data(), copied));
        }
        if (buffer.size() >= 32768) {
            return std::filesystem::path(std::wstring(buffer.data(), copied));
        }
        buffer.resize(buffer.size() * 2, L'\0');
    }
    return {};
}

namespace {

std::wstring stripExtendedLocalDrivePrefix(std::wstring pathStr) {
    if (pathStr.size() >= 7 && pathStr.starts_with(L"\\\\?\\") &&
        std::iswalpha(pathStr[4]) && pathStr[5] == L':' && pathStr[6] == L'\\' &&
        pathStr.size() - 4 < MAX_PATH) {
        return pathStr.substr(4);
    }
    return pathStr;
}

std::wstring normalizeComparePath(std::wstring pathStr) {
    pathStr = stripExtendedLocalDrivePrefix(std::move(pathStr));
    for (wchar_t& ch : pathStr) {
        if (ch == L'/') ch = L'\\';
        ch = static_cast<wchar_t>(std::towlower(ch));
    }
    while (pathStr.size() > 3 && !pathStr.empty() && pathStr.back() == L'\\') {
        pathStr.pop_back();
    }
    return pathStr;
}

bool isUnderDirectoryPrefix(const std::wstring& normTarget, const std::wstring& normBase) {
    if (normBase.empty() || normTarget.size() < normBase.size()) {
        return false;
    }
    if (normTarget.compare(0, normBase.size(), normBase) != 0) {
        return false;
    }
    return normTarget.size() == normBase.size() || normTarget[normBase.size()] == L'\\';
}

bool isSafeResolvedLocalDirectory(const std::filesystem::path& resolved, bool requireNonSystemOwner) noexcept {
    const std::wstring norm = normalizeComparePath(resolved.wstring());
    // 1. 必须为本地驱动器下的具体子目录（排除驱动器根目录本身、UNC 共享及 \\.\ 设备命名空间）
    if (norm.size() <= 3 || !std::iswalpha(norm[0]) || norm[1] != L':' || norm[2] != L'\\') {
        return false;
    }

    // 2. 严禁任何重解析点解析到 %SystemRoot%（如 C:\Windows 及其任意子目录）
    wchar_t winDirBuf[MAX_PATH] = {};
    const UINT winDirLen = GetWindowsDirectoryW(winDirBuf, MAX_PATH);
    if (winDirLen > 0 && winDirLen < MAX_PATH) {
        const std::wstring normWinDir = normalizeComparePath(std::wstring(winDirBuf, winDirLen));
        if (isUnderDirectoryPrefix(norm, normWinDir)) {
            return false;
        }
    }

    // 3. 提权运行时经过重解析点跳转的目标目录，严禁归属 SYSTEM / LocalService / NetworkService
    if (requireNonSystemOwner) {
        PSID ownerSid = nullptr;
        PSECURITY_DESCRIPTOR sd = nullptr;
        const DWORD secErr = GetNamedSecurityInfoW(
            resolved.c_str(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &ownerSid,
            nullptr,
            nullptr,
            nullptr,
            &sd);
        if (secErr != ERROR_SUCCESS || !ownerSid) {
            if (sd) LocalFree(sd);
            return false;
        }
        const bool isSystemOwned =
            IsWellKnownSid(ownerSid, WinLocalSystemSid) ||
            IsWellKnownSid(ownerSid, WinLocalServiceSid) ||
            IsWellKnownSid(ownerSid, WinNetworkServiceSid);
        LocalFree(sd);
        if (isSystemOwned) {
            return false;
        }
    }
    return true;
}

constexpr const wchar_t* kDefaultCustomDataDirRegSubKey = L"Software\\Tools3000";
constexpr const wchar_t* kCustomDataDirRegValueName = L"DataDir";

std::mutex g_customDataDirMutex;
std::wstring g_customDataDirRegSubKey = kDefaultCustomDataDirRegSubKey;
bool g_customDataDirCacheValid = false;
bool g_customDataDirCacheUsable = false;
std::filesystem::path g_customDataDirCachedPath;
std::atomic<bool> g_customDataDirFallbackActive{false};

std::wstring trimWidePathText(std::wstring text) {
    while (!text.empty() && text.back() == L'\0') {
        text.pop_back();
    }
    auto isSpace = [](wchar_t ch) noexcept {
        return ch == L' ' || ch == L'\t' || ch == L'\r' || ch == L'\n';
    };
    while (!text.empty() && isSpace(text.front())) {
        text.erase(text.begin());
    }
    while (!text.empty() && isSpace(text.back())) {
        text.pop_back();
    }
    if (text.size() >= 2 && text.front() == L'"' && text.back() == L'"') {
        text = text.substr(1, text.size() - 2);
        while (!text.empty() && isSpace(text.front())) text.erase(text.begin());
        while (!text.empty() && isSpace(text.back())) text.pop_back();
    }
    return text;
}

bool isUncOrDevicePathW(std::wstring_view raw) noexcept {
    if (raw.size() >= 7 && raw.starts_with(L"\\\\?\\") &&
        std::iswalpha(raw[4]) && raw[5] == L':' && (raw[6] == L'\\' || raw[6] == L'/')) {
        return false;
    }
    if (raw.size() >= 2 && ((raw[0] == L'\\' && raw[1] == L'\\') || (raw[0] == L'/' && raw[1] == L'/'))) {
        return true;
    }
    return false;
}

bool isLocalDriveSubdirectoryW(const std::wstring& raw) noexcept {
    if (isUncOrDevicePathW(raw)) {
        return false;
    }
    const std::wstring norm = normalizeComparePath(raw);
    return norm.size() > 3 && std::iswalpha(norm[0]) && norm[1] == L':' && norm[2] == L'\\';
}

bool hasUnresolvedSymlinkOrMountPoint(const std::filesystem::path& target) noexcept {
    if (target.empty()) {
        return false;
    }
    std::filesystem::path cur = target.lexically_normal();
    const std::filesystem::path root = cur.root_path();
    while (!cur.empty() && cur != root) {
        const DWORD attrs = GetFileAttributesW(cur.c_str());
        if (attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0) {
            WIN32_FIND_DATAW fd{};
            HANDLE hFind = FindFirstFileW(cur.c_str(), &fd);
            if (hFind != INVALID_HANDLE_VALUE) {
                FindClose(hFind);
                if (fd.dwReserved0 == IO_REPARSE_TAG_SYMLINK ||
                    fd.dwReserved0 == IO_REPARSE_TAG_MOUNT_POINT) {
                    return true;
                }
            }
        }
        const auto parent = cur.parent_path();
        if (parent.empty() || parent == cur) {
            break;
        }
        cur = parent;
    }
    return false;
}

bool probeDirectoryAccessibleAndWritable(const std::filesystem::path& dir) noexcept {
    try {
        if (dir.empty()) {
            return false;
        }
        const std::wstring raw = dir.wstring();
        if (!isLocalDriveSubdirectoryW(raw)) {
            return false;
        }
        const std::wstring norm = normalizeComparePath(raw);
        const wchar_t rootBuf[4] = {static_cast<wchar_t>(std::towupper(norm[0])), L':', L'\\', L'\0'};
        const UINT driveType = GetDriveTypeW(rootBuf);
        if (driveType == DRIVE_UNKNOWN || driveType == DRIVE_NO_ROOT_DIR || driveType == DRIVE_CDROM) {
            return false;
        }

        std::error_code ec;
        if (std::filesystem::exists(dir, ec)) {
            if (ec || !std::filesystem::is_directory(dir, ec) || ec) {
                return false;
            }
        } else {
            ec.clear();
            if (!std::filesystem::create_directories(dir, ec) && !std::filesystem::is_directory(dir, ec)) {
                return false;
            }
        }

        const std::wstring probeName =
            L".t3k_write_probe_" + std::to_wstring(GetCurrentProcessId()) +
            L"_" + std::to_wstring(GetTickCount64()) + L".tmp";
        const std::filesystem::path probePath = dir / probeName;
        HANDLE hProbe = CreateFileW(
            probePath.c_str(),
            GENERIC_WRITE,
            0,
            nullptr,
            CREATE_ALWAYS,
            FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_TEMPORARY | FILE_FLAG_DELETE_ON_CLOSE,
            nullptr);
        if (hProbe == INVALID_HANDLE_VALUE) {
            return false;
        }
        const char marker = '1';
        DWORD written = 0;
        const BOOL writeOk = WriteFile(hProbe, &marker, 1, &written, nullptr);
        CloseHandle(hProbe);
        return writeOk != FALSE && written == 1;
    } catch (...) {
        return false;
    }
}

std::optional<std::filesystem::path> readConfiguredCustomDataDirLocked() {
    HKEY hKey = nullptr;
    if (RegOpenKeyExW(HKEY_CURRENT_USER, g_customDataDirRegSubKey.c_str(), 0, KEY_READ, &hKey) != ERROR_SUCCESS) {
        return std::nullopt;
    }
    DWORD valueType = 0;
    DWORD byteLen = 0;
    std::optional<std::filesystem::path> result;
    const LSTATUS probeSt = RegQueryValueExW(
        hKey, kCustomDataDirRegValueName, nullptr, &valueType, nullptr, &byteLen);
    if (probeSt == ERROR_SUCCESS &&
        (valueType == REG_SZ || valueType == REG_EXPAND_SZ) &&
        byteLen >= sizeof(wchar_t) &&
        byteLen <= 65536u) {
        std::wstring buf(byteLen / sizeof(wchar_t) + 1u, L'\0');
        DWORD actualBytes = static_cast<DWORD>(buf.size() * sizeof(wchar_t));
        if (RegQueryValueExW(
                hKey, kCustomDataDirRegValueName, nullptr, &valueType,
                reinterpret_cast<LPBYTE>(buf.data()), &actualBytes) == ERROR_SUCCESS) {
            buf.resize(actualBytes / sizeof(wchar_t));
            std::wstring cleaned = trimWidePathText(std::move(buf));
            if (!cleaned.empty()) {
                result = std::filesystem::path(std::move(cleaned));
            }
        }
    }
    RegCloseKey(hKey);
    return result;
}

std::optional<std::filesystem::path> resolveCustomDataDirLocked() {
    if (!g_customDataDirCacheValid) {
        g_customDataDirCacheUsable = false;
        g_customDataDirCachedPath.clear();

        const auto configured = readConfiguredCustomDataDirLocked();
        if (!configured.has_value()) {
            g_customDataDirFallbackActive.store(false, std::memory_order_release);
        } else {
            const std::wstring raw = configured->wstring();
            bool ok = false;
            std::filesystem::path resolved;
            if (!isUncOrDevicePathW(raw) && isLocalDriveSubdirectoryW(raw) && configured->is_absolute()) {
                resolved = WinUtils::resolveTrustedDirectoryPath(*configured);
                if (!hasUnresolvedSymlinkOrMountPoint(resolved) &&
                    isSafeResolvedLocalDirectory(resolved, false) &&
                    probeDirectoryAccessibleAndWritable(resolved)) {
                    ok = true;
                }
            }
            if (ok) {
                g_customDataDirCacheUsable = true;
                g_customDataDirCachedPath = std::move(resolved);
                g_customDataDirFallbackActive.store(false, std::memory_order_release);
            } else {
                // 目标驱动器离线或不可写时，严禁清空或篡改 HKCU 注册表指针，仅置位原子回退标志
                g_customDataDirCacheUsable = false;
                g_customDataDirCachedPath.clear();
                g_customDataDirFallbackActive.store(true, std::memory_order_release);
            }
        }
        g_customDataDirCacheValid = true;
    }

    if (g_customDataDirCacheUsable && !g_customDataDirCachedPath.empty()) {
        return g_customDataDirCachedPath;
    }
    return std::nullopt;
}

bool equalsIgnoreAsciiCaseW(std::wstring_view a, std::wstring_view b) noexcept {
    if (a.size() != b.size()) {
        return false;
    }
    for (size_t i = 0; i < a.size(); ++i) {
        wchar_t ca = a[i];
        wchar_t cb = b[i];
        if (ca >= L'A' && ca <= L'Z') ca = static_cast<wchar_t>(ca + (L'a' - L'A'));
        if (cb >= L'A' && cb <= L'Z') cb = static_cast<wchar_t>(cb + (L'a' - L'A'));
        if (ca != cb) {
            return false;
        }
    }
    return true;
}

} // namespace

std::filesystem::path WinUtils::resolveTrustedDirectoryPath(const std::filesystem::path& rawDir) {
    if (rawDir.empty()) {
        return rawDir;
    }

    // 向上定位最近存在的祖先目录（支持首次启动时末尾 config / logs 子目录尚未创建的场景）
    std::filesystem::path probe = rawDir.lexically_normal();
    std::vector<std::filesystem::path> missingTail;
    std::error_code ec;
    while (!probe.empty() && !std::filesystem::exists(probe, ec)) {
        ec.clear();
        const auto parent = probe.parent_path();
        if (parent.empty() || parent == probe) {
            return rawDir;
        }
        if (!probe.filename().empty()) {
            missingTail.push_back(probe.filename());
        }
        probe = parent;
    }
    if (ec || probe.empty() || !std::filesystem::is_directory(probe, ec) || ec) {
        return rawDir;
    }

    const std::filesystem::path canonicalBaseRaw = std::filesystem::canonical(probe, ec);
    if (ec || canonicalBaseRaw.empty()) {
        return rawDir;
    }
    std::filesystem::path canonicalBase(stripExtendedLocalDrivePrefix(canonicalBaseRaw.wstring()));

    // 检查是否确实经过了重解析点（Directory Junction / Symlink）
    const bool traversedReparse =
        normalizeComparePath(probe.wstring()) != normalizeComparePath(canonicalBase.wstring());
    if (traversedReparse) {
        const bool elevated = isProcessElevated();
        if (!isSafeResolvedLocalDirectory(canonicalBase, elevated)) {
            // 不信任的目标（如指向 %SystemRoot% / UNC / SYSTEM 拥有目录）：拒绝解析，交由下游 fail-closed 拦截
            return rawDir;
        }
    }

    std::filesystem::path result = std::move(canonicalBase);
    for (auto it = missingTail.rbegin(); it != missingTail.rend(); ++it) {
        result /= *it;
    }
    return result;
}

std::filesystem::path WinUtils::getExeDirectory() {
    return resolveTrustedDirectoryPath(getExePath().parent_path());
}

bool WinUtils::isPortableMode() {
    const auto exeDir = getExeDirectory();
    std::error_code ec;
    if (std::filesystem::is_directory(exeDir / L".tools3000", ec)) return true;
    if (std::filesystem::is_directory(exeDir / L"data", ec)) return true;
    if (std::filesystem::is_directory(exeDir / L"portable_data", ec)) return true;
    if (std::filesystem::is_regular_file(exeDir / L"portable.flag", ec) &&
        !std::filesystem::exists(exeDir / L"unins000.exe", ec)) {
        return true;
    }
    return false;
}

std::filesystem::path WinUtils::getDefaultStandardDataDirectory() {
    wchar_t path[MAX_PATH] = {};
    if (SUCCEEDED(SHGetFolderPathW(nullptr, CSIDL_LOCAL_APPDATA, nullptr, 0, path))) {
        return resolveTrustedDirectoryPath(std::filesystem::path(path) / L"Tools3000");
    }
    return resolveTrustedDirectoryPath(getExeDirectory() / L"data");
}

std::optional<std::filesystem::path> WinUtils::readConfiguredCustomDataDirectory() {
    std::lock_guard<std::mutex> lock(g_customDataDirMutex);
    return readConfiguredCustomDataDirLocked();
}

void WinUtils::invalidateCustomDataDirectoryCache() noexcept {
    std::lock_guard<std::mutex> lock(g_customDataDirMutex);
    g_customDataDirCacheValid = false;
    g_customDataDirCacheUsable = false;
    g_customDataDirCachedPath.clear();
    g_customDataDirFallbackActive.store(false, std::memory_order_release);
}

void WinUtils::setCustomDataDirectoryRegistrySubKeyForTesting(const std::wstring& subKey) {
    std::lock_guard<std::mutex> lock(g_customDataDirMutex);
    g_customDataDirRegSubKey = subKey.empty() ? std::wstring(kDefaultCustomDataDirRegSubKey) : subKey;
    g_customDataDirCacheValid = false;
    g_customDataDirCacheUsable = false;
    g_customDataDirCachedPath.clear();
    g_customDataDirFallbackActive.store(false, std::memory_order_release);
}

bool WinUtils::isCustomDataDirectoryFallbackActive() {
    if (isPortableMode()) {
        return false;
    }
    {
        std::lock_guard<std::mutex> lock(g_customDataDirMutex);
        if (!g_customDataDirCacheValid) {
            (void)resolveCustomDataDirLocked();
        }
    }
    return g_customDataDirFallbackActive.load(std::memory_order_acquire);
}

bool WinUtils::isUsingCustomDataDirectory() {
    if (isPortableMode()) {
        return false;
    }
    const auto configured = readConfiguredCustomDataDirectory();
    if (!configured.has_value()) {
        return false;
    }
    const std::wstring raw = configured->wstring();
    if (isUncOrDevicePathW(raw) || !isLocalDriveSubdirectoryW(raw) || !configured->is_absolute()) {
        return false;
    }
    const auto active = getAppDataDirectory();
    if (active.empty()) {
        return false;
    }
    const auto resolvedConfigured = resolveTrustedDirectoryPath(*configured);
    if (hasUnresolvedSymlinkOrMountPoint(resolvedConfigured)) {
        return false;
    }
    const std::wstring normActive = normalizeComparePath(active.wstring());
    const std::wstring normConfigured = normalizeComparePath(resolvedConfigured.wstring());
    if (normActive != normConfigured) {
        return false;
    }
    const auto defaultDir = getDefaultStandardDataDirectory();
    if (!defaultDir.empty() && normActive == normalizeComparePath(defaultDir.wstring())) {
        return false;
    }
    return !g_customDataDirFallbackActive.load(std::memory_order_acquire);
}

bool WinUtils::isKnownTools3000DataEntry(const std::wstring& lowerName) noexcept {
    if (lowerName.empty()) {
        return false;
    }
    static constexpr std::array<std::wstring_view, 41> kWhitelist = {
        // Whitelist directories
        L"config",
        L"clipboard",
        L"todo",
        L"pins",
        L"gestures",
        L"translate",
        L"ocr",
        L"models",
        L"cache",
        L"backups",
        L"logs",
        L"exports",
        L"crashdumps",
        L"crashes",
        L"temp",
        L"search",
        L"plugins",
        L"history",
        L"screenshots",
        L"recordings",
        L"thumbnails",
        L"studio",
        L"data",
        L"stats",
        L"locales",
        L"updates",
        L"feedback",
        L"folder_indexes",
        L"studio_recovery",
        L"webview2_data",
        // Whitelist root files
        L"tools3000.db",
        L"tools3000.db.delta",
        L"feedback_history.json",
        L"search_history.json",
        L"run_history.json",
        L"todo_layout.json",
        L"config.json",
        L"config.json.bak",
        L"launcher_frecency.json",
        L"run history.csv",
        L"search history.csv",
    };
    for (const auto entry : kWhitelist) {
        if (equalsIgnoreAsciiCaseW(lowerName, entry)) {
            return true;
        }
    }
    return false;
}

std::filesystem::path WinUtils::getAppDataDirectory() {
    const auto exeDir = getExeDirectory();
    std::error_code ec;

    // 1. CI/测试/子进程环境变量最高优先级：只接受绝对路径，避免主进程与子进程因工作目录不同而落到两个位置。
    const DWORD overrideLength = GetEnvironmentVariableW(L"TOOLS3000_DATA_ROOT", nullptr, 0);
    if (overrideLength > 1) {
        std::vector<wchar_t> overrideBuffer(overrideLength);
        const DWORD copied = GetEnvironmentVariableW(
            L"TOOLS3000_DATA_ROOT", overrideBuffer.data(), overrideLength);
        if (copied > 0 && copied < overrideLength) {
            std::filesystem::path overridePath(overrideBuffer.data());
            if (overridePath.is_absolute()) {
                overridePath = resolveTrustedDirectoryPath(overridePath);
                std::filesystem::create_directories(overridePath, ec);
                if (!ec) return resolveTrustedDirectoryPath(overridePath);
                ec.clear();
            }
        }
    }

    // 2. 便携模式检测：若主程序同级目录下存在 .tools3000 / data / portable_data 目录或 portable.flag，
    //    100% 忽略 HKCU 自定义数据目录指针，保持绿色零泄漏最高优先级。
    if (std::filesystem::is_directory(exeDir / L".tools3000", ec)) {
        return resolveTrustedDirectoryPath(exeDir / L".tools3000");
    }
    if (std::filesystem::is_directory(exeDir / L"data", ec)) {
        return resolveTrustedDirectoryPath(exeDir / L"data");
    }
    if (std::filesystem::is_directory(exeDir / L"portable_data", ec)) {
        return resolveTrustedDirectoryPath(exeDir / L"portable_data");
    }

    // 2b. 显式 portable.flag（官方 portable.zip 标配标记，且非 Inno Setup 安装目录）：
    //     自动创建 exeDir\data 作为真正便携数据目录；若此前因旧版未识别 portable.flag 而将配置落在
    //     %LOCALAPPDATA%\Tools3000\config\config.json，无损复制迁移至 data\config\ 以防老便携用户升级后丢配置。
    if (std::filesystem::is_regular_file(exeDir / L"portable.flag", ec) &&
        !std::filesystem::exists(exeDir / L"unins000.exe", ec)) {
        auto portableDataDir = exeDir / L"data";
        std::filesystem::create_directories(portableDataDir / L"config", ec);
        if (!ec) {
            const auto targetCfg = portableDataDir / L"config" / L"config.json";
            std::error_code migEc;
            if (!std::filesystem::exists(targetCfg, migEc) ||
                std::filesystem::file_size(targetCfg, migEc) == 0) {
                wchar_t localPath[MAX_PATH] = {};
                if (SUCCEEDED(SHGetFolderPathW(nullptr, CSIDL_LOCAL_APPDATA, nullptr, 0, localPath))) {
                    const auto legacyCfg = std::filesystem::path(localPath) / L"Tools3000" / L"config" / L"config.json";
                    std::error_code srcEc;
                    if (std::filesystem::is_regular_file(legacyCfg, srcEc) &&
                        std::filesystem::file_size(legacyCfg, srcEc) > 0 && !srcEc) {
                        std::filesystem::copy_file(
                            legacyCfg, targetCfg,
                            std::filesystem::copy_options::overwrite_existing, migEc);
                        const auto legacyBak = std::filesystem::path(localPath) / L"Tools3000" / L"config" / L"config.json.bak";
                        if (std::filesystem::is_regular_file(legacyBak, srcEc) && !srcEc) {
                            std::filesystem::copy_file(
                                legacyBak, portableDataDir / L"config" / L"config.json.bak",
                                std::filesystem::copy_options::overwrite_existing, migEc);
                        }
                    }
                }
            }
            return resolveTrustedDirectoryPath(portableDataDir);
        }
        ec.clear();
    }

    // 3. 标准安装模式自定义数据目录：读取 HKCU\Software\Tools3000\DataDir（离线/不可写时优雅回退且保留注册表值）
    {
        std::lock_guard<std::mutex> lock(g_customDataDirMutex);
        if (const auto customDir = resolveCustomDataDirLocked(); customDir.has_value()) {
            return *customDir;
        }
    }

    // 4. 标准系统默认模式：回退到 %LOCALAPPDATA%\Tools3000
    auto defaultDir = getDefaultStandardDataDirectory();
    std::filesystem::create_directories(defaultDir, ec);
    return resolveTrustedDirectoryPath(defaultDir);
}

std::filesystem::path WinUtils::getLogDirectory() {
    auto dir = getAppDataDirectory() / L"logs";
    std::error_code ec;
    std::filesystem::create_directories(dir, ec);
    return dir;
}

std::filesystem::path WinUtils::getConfigDirectory() {
    auto dir = getAppDataDirectory() / L"config";
    std::error_code ec;
    std::filesystem::create_directories(dir, ec);
    return dir;
}

namespace {

using WNetGetConnectionWFn = DWORD(WINAPI*)(LPCWSTR, LPWSTR, LPDWORD);

WNetGetConnectionWFn resolveWNetGetConnectionW() noexcept {
    static const WNetGetConnectionWFn fn = []() noexcept -> WNetGetConnectionWFn {
        HMODULE hMpr = LoadLibraryW(L"mpr.dll");
        if (!hMpr) return nullptr;
        return reinterpret_cast<WNetGetConnectionWFn>(
            GetProcAddress(hMpr, "WNetGetConnectionW"));
    }();
    return fn;
}

/// 从当前用户注册表读取持久化映射网络驱动器的远程路径（纯本地注册表读取，0 网络开销）
std::wstring readRememberedNetworkDriveRemotePath(char letter) {
    wchar_t subKey[64]{};
    swprintf_s(subKey, L"Network\\%c", static_cast<wchar_t>(letter));
    HKEY hKey = nullptr;
    if (RegOpenKeyExW(HKEY_CURRENT_USER, subKey, 0, KEY_READ, &hKey) != ERROR_SUCCESS) {
        return {};
    }
    wchar_t buf[1024]{};
    DWORD bytes = sizeof(buf) - sizeof(wchar_t);
    DWORD type = 0;
    std::wstring result;
    if (RegQueryValueExW(hKey, L"RemotePath", nullptr, &type,
                         reinterpret_cast<LPBYTE>(buf), &bytes) == ERROR_SUCCESS &&
        (type == REG_SZ || type == REG_EXPAND_SZ)) {
        buf[(sizeof(buf) / sizeof(wchar_t)) - 1] = L'\0';
        result.assign(buf);
    }
    RegCloseKey(hKey);
    return result;
}

/// 从 UNC 路径提取共享末段名称作为离线/快速卷标兜底（如 \\192.168.1.10\Media -> Media）
std::wstring deriveUncFallbackLabel(const std::wstring& remoteUnc) {
    if (remoteUnc.empty()) return {};
    std::wstring trimmed = remoteUnc;
    while (!trimmed.empty() && (trimmed.back() == L'\\' || trimmed.back() == L'/')) {
        trimmed.pop_back();
    }
    const size_t pos = trimmed.find_last_of(L"\\/");
    if (pos != std::wstring::npos && pos + 1 < trimmed.size()) {
        return trimmed.substr(pos + 1);
    }
    return trimmed;
}

/// 非阻塞查询映射网络驱动器的连接状态与远程 UNC（严格限制等待上限，绝不在离线 NAS 上卡死 UI）
void populateNetworkDriveInfo(WinUtils::SystemDriveInfo& info) {
    info.isNetworkDrive = true;
    info.online = false;

    const wchar_t localName[3] = {static_cast<wchar_t>(info.letter), L':', L'\0'};
    if (auto wnetGetConn = resolveWNetGetConnectionW()) {
        DWORD bufChars = 512;
        std::wstring remoteBuf(bufChars, L'\0');
        DWORD rc = wnetGetConn(localName, remoteBuf.data(), &bufChars);
        if (rc == ERROR_MORE_DATA && bufChars > 0 && bufChars <= 32768) {
            remoteBuf.assign(bufChars, L'\0');
            rc = wnetGetConn(localName, remoteBuf.data(), &bufChars);
        }
        if (rc == NO_ERROR) {
            remoteBuf.resize(wcslen(remoteBuf.c_str()));
            info.remoteUnc = remoteBuf;
            info.online = true;
        } else if (rc == ERROR_CONNECTION_UNAVAIL) {
            remoteBuf.resize(wcslen(remoteBuf.c_str()));
            info.remoteUnc = remoteBuf;
            info.online = false;
        }
    }

    if (info.remoteUnc.empty()) {
        info.remoteUnc = readRememberedNetworkDriveRemotePath(info.letter);
    }
    if (info.volumeLabel.empty() && !info.remoteUnc.empty()) {
        info.volumeLabel = deriveUncFallbackLabel(info.remoteUnc);
    }

    // 离线网络盘直接跳过卷标与空间查询，耗时 < 1ms
    if (!info.online) {
        return;
    }

    // 即便 WNetGetConnectionW 返回 NO_ERROR，NAS 刚休眠/断电时 SMB 统计仍可能阻塞数十秒，
    // 这里施加上限 60ms 的异步限时探测保护，超时立即降级为离线状态不阻塞设置页。
    struct NetStatProbe {
        std::mutex mtx;
        std::condition_variable cv;
        bool done = false;
        bool ok = false;
        std::wstring volumeLabel;
        std::wstring fileSystem;
        uint64_t totalBytes = 0;
        uint64_t freeBytes = 0;
    };
    auto probe = std::make_shared<NetStatProbe>();
    const std::wstring drivePath = info.path;
    std::thread([probe, drivePath]() {
        wchar_t volumeName[MAX_PATH + 1] = {};
        wchar_t fileSystemName[MAX_PATH + 1] = {};
        DWORD serialNumber = 0, maxComponentLen = 0, flags = 0;
        const BOOL volOk = GetVolumeInformationW(
            drivePath.c_str(), volumeName, MAX_PATH + 1,
            &serialNumber, &maxComponentLen, &flags,
            fileSystemName, MAX_PATH + 1);
        ULARGE_INTEGER freeBytesAvailable{}, totalNumberOfBytes{}, totalNumberOfFreeBytes{};
        const BOOL spaceOk = GetDiskFreeSpaceExW(
            drivePath.c_str(), &freeBytesAvailable, &totalNumberOfBytes, &totalNumberOfFreeBytes);
        {
            std::lock_guard<std::mutex> lock(probe->mtx);
            probe->ok = (volOk != FALSE) || (spaceOk != FALSE);
            if (volOk) {
                probe->volumeLabel = volumeName;
                probe->fileSystem = fileSystemName;
            }
            if (spaceOk) {
                probe->totalBytes = totalNumberOfBytes.QuadPart;
                probe->freeBytes = totalNumberOfFreeBytes.QuadPart;
            }
            probe->done = true;
        }
        probe->cv.notify_one();
    }).detach();

    constexpr auto kRemoteStatTimeout = std::chrono::milliseconds(60);
    std::unique_lock<std::mutex> lock(probe->mtx);
    if (probe->cv.wait_for(lock, kRemoteStatTimeout, [&]() { return probe->done; })) {
        if (probe->ok) {
            if (!probe->volumeLabel.empty()) info.volumeLabel = probe->volumeLabel;
            if (!probe->fileSystem.empty()) info.fileSystem = probe->fileSystem;
            info.totalBytes = probe->totalBytes;
            info.freeBytes = probe->freeBytes;
            info.online = true;
        } else {
            info.online = false;
        }
    } else {
        // 超时未能响应：判定当前网络不可达，保留 UNC 与缓存卷标，立即返回
        info.online = false;
    }
}

}  // namespace

std::vector<WinUtils::SystemDriveInfo> WinUtils::getSystemDrives() {
    std::vector<SystemDriveInfo> drives;
    std::array<bool, 26> seenLetters{};
    DWORD driveMask = GetLogicalDrives();
    for (char letter = 'A'; letter <= 'Z'; ++letter) {
        if (!(driveMask & (1u << (letter - 'A')))) continue;
        seenLetters[static_cast<size_t>(letter - 'A')] = true;

        SystemDriveInfo info;
        info.letter = letter;
        info.path = std::wstring{static_cast<wchar_t>(letter), L':', L'\\'};

        UINT driveType = GetDriveTypeW(info.path.c_str());
        switch (driveType) {
            case DRIVE_FIXED:     info.typeStr = L"fixed"; break;
            case DRIVE_REMOTE:    info.typeStr = L"remote"; break;
            case DRIVE_REMOVABLE: info.typeStr = L"removable"; break;
            case DRIVE_CDROM:     info.typeStr = L"cdrom"; break;
            case DRIVE_RAMDISK:   info.typeStr = L"ramdisk"; break;
            default:              info.typeStr = L"unknown"; break;
        }

        if (driveType == DRIVE_REMOTE) {
            populateNetworkDriveInfo(info);
        } else {
            wchar_t volumeName[MAX_PATH + 1] = {};
            wchar_t fileSystemName[MAX_PATH + 1] = {};
            DWORD serialNumber = 0, maxComponentLen = 0, flags = 0;
            if (GetVolumeInformationW(info.path.c_str(), volumeName, MAX_PATH + 1,
                                     &serialNumber, &maxComponentLen, &flags,
                                     fileSystemName, MAX_PATH + 1)) {
                info.volumeLabel = volumeName;
                info.fileSystem = fileSystemName;
            }

            ULARGE_INTEGER freeBytesAvailable, totalNumberOfBytes, totalNumberOfFreeBytes;
            if (GetDiskFreeSpaceExW(info.path.c_str(), &freeBytesAvailable, &totalNumberOfBytes, &totalNumberOfFreeBytes)) {
                info.totalBytes = totalNumberOfBytes.QuadPart;
                info.freeBytes = totalNumberOfFreeBytes.QuadPart;
            }
        }

        drives.push_back(std::move(info));
    }

    // 兜底补齐 HKCU\Network 中已持久化记住但未出现在 GetLogicalDrives() 中的离线映射网络盘
    for (char letter = 'A'; letter <= 'Z'; ++letter) {
        if (seenLetters[static_cast<size_t>(letter - 'A')]) continue;
        std::wstring remoteUnc = readRememberedNetworkDriveRemotePath(letter);
        if (remoteUnc.empty()) continue;

        SystemDriveInfo info;
        info.letter = letter;
        info.path = std::wstring{static_cast<wchar_t>(letter), L':', L'\\'};
        info.typeStr = L"remote";
        info.isNetworkDrive = true;
        info.remoteUnc = remoteUnc;
        info.volumeLabel = deriveUncFallbackLabel(remoteUnc);
        info.online = false;
        drives.push_back(std::move(info));
    }

    std::sort(drives.begin(), drives.end(), [](const SystemDriveInfo& a, const SystemDriveInfo& b) {
        return a.letter < b.letter;
    });
    return drives;
}

bool WinUtils::flushFileToPhysicalDisk(HANDLE hFile) {
    if (!hFile || hFile == INVALID_HANDLE_VALUE) return false;
    return FlushFileBuffers(hFile) != FALSE;
}

bool WinUtils::atomicWriteFileWithFlush(const std::wstring& targetPath, const std::string& data) {
    return tools3000::common::atomicWriteFileWithFlush(targetPath, data);
}

bool WinUtils::isPathOnRotationalDisk(const std::filesystem::path& path) noexcept {
    wchar_t driveLetter = L'\0';
    try {
        const std::wstring raw = path.wstring();
        if (raw.size() >= 2 && raw[1] == L':') {
            driveLetter = raw[0];
        } else {
            const std::wstring exeRaw = getExePath().wstring();
            if (exeRaw.size() >= 2 && exeRaw[1] == L':') {
                driveLetter = exeRaw[0];
            }
        }
    } catch (...) {
        return false;
    }

    if (driveLetter >= L'a' && driveLetter <= L'z') {
        driveLetter = static_cast<wchar_t>(driveLetter - (L'a' - L'A'));
    }
    if (driveLetter < L'A' || driveLetter > L'Z') {
        return false;
    }

    // 每盘符无锁原子缓存：0=未探测, 1=SSD/非机械盘, 2=机械硬盘(HDD)
    static std::array<std::atomic<int8_t>, 26> s_rotationalCache{};

    const size_t idx = static_cast<size_t>(driveLetter - L'A');
    const int8_t cached = s_rotationalCache[idx].load(std::memory_order_acquire);
    if (cached != 0) {
        return cached == 2;
    }

    bool isRotational = false;
    wchar_t volPath[] = L"\\\\.\\C:";
    volPath[4] = driveLetter;
    HANDLE hVol = CreateFileW(
        volPath,
        0,  // 零权限句柄即可查询存储设备属性，无需管理员权限
        FILE_SHARE_READ | FILE_SHARE_WRITE,
        nullptr,
        OPEN_EXISTING,
        0,
        nullptr);
    if (hVol != INVALID_HANDLE_VALUE) {
        STORAGE_PROPERTY_QUERY seekQuery{};
        seekQuery.PropertyId = StorageDeviceSeekPenaltyProperty;
        seekQuery.QueryType = PropertyStandardQuery;
        DEVICE_SEEK_PENALTY_DESCRIPTOR seekDesc{};
        DWORD bytesRet = 0;
        if (DeviceIoControl(
                hVol,
                IOCTL_STORAGE_QUERY_PROPERTY,
                &seekQuery,
                sizeof(seekQuery),
                &seekDesc,
                sizeof(seekDesc),
                &bytesRet,
                nullptr) &&
            bytesRet >= sizeof(DEVICE_SEEK_PENALTY_DESCRIPTOR)) {
            isRotational = (seekDesc.IncursSeekPenalty != FALSE);
        } else {
            // 部分老式 SATA/AHCI/RAID 控制器不支持 SeekPenalty，回退检测 TRIM 支持
            STORAGE_PROPERTY_QUERY trimQuery{};
            trimQuery.PropertyId = StorageDeviceTrimProperty;
            trimQuery.QueryType = PropertyStandardQuery;
            DEVICE_TRIM_DESCRIPTOR trimDesc{};
            bytesRet = 0;
            if (DeviceIoControl(
                    hVol,
                    IOCTL_STORAGE_QUERY_PROPERTY,
                    &trimQuery,
                    sizeof(trimQuery),
                    &trimDesc,
                    sizeof(trimDesc),
                    &bytesRet,
                    nullptr) &&
                bytesRet >= sizeof(DEVICE_TRIM_DESCRIPTOR)) {
                isRotational = (trimDesc.TrimEnabled == FALSE);
            }
        }
        CloseHandle(hVol);
    }

    s_rotationalCache[idx].store(isRotational ? int8_t{2} : int8_t{1}, std::memory_order_release);
    return isRotational;
}

bool WinUtils::enterBackgroundIoPriority() noexcept {
    return SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) != FALSE;
}

void WinUtils::leaveBackgroundIoPriority() noexcept {
    (void)SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_END);
}

bool WinUtils::prefetchFileToOsCache(const std::filesystem::path& path, size_t maxBytes) noexcept {
    if (path.empty() || maxBytes == 0) {
        return false;
    }

    std::wstring widePath;
    try {
        widePath = path.wstring();
    } catch (...) {
        return false;
    }
    if (widePath.empty()) {
        return false;
    }

    HANDLE hFile = CreateFileW(
        widePath.c_str(),
        GENERIC_READ,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        nullptr,
        OPEN_EXISTING,
        FILE_ATTRIBUTE_NORMAL | FILE_FLAG_SEQUENTIAL_SCAN,
        nullptr);
    if (hFile == INVALID_HANDLE_VALUE) {
        return false;
    }

    LARGE_INTEGER fileSize{};
    if (!GetFileSizeEx(hFile, &fileSize) || fileSize.QuadPart <= 0) {
        CloseHandle(hFile);
        return false;
    }

    const uint64_t cappedSize = (std::min)(static_cast<uint64_t>(fileSize.QuadPart),
                                           static_cast<uint64_t>(maxBytes));
    const size_t mapBytes = static_cast<size_t>(cappedSize);

    bool prefetched = false;
    HANDLE hMapping = CreateFileMappingW(hFile, nullptr, PAGE_READONLY, 0, 0, nullptr);
    if (hMapping != nullptr) {
        void* view = MapViewOfFile(hMapping, FILE_MAP_READ, 0, 0, mapBytes);
        if (view != nullptr) {
            using PrefetchVirtualMemoryFn = BOOL(WINAPI*)(
                HANDLE, ULONG_PTR, PWIN32_MEMORY_RANGE_ENTRY, ULONG);
            static PrefetchVirtualMemoryFn s_prefetchFn = []() noexcept -> PrefetchVirtualMemoryFn {
                HMODULE hKernel = GetModuleHandleW(L"kernel32.dll");
                if (!hKernel) return nullptr;
                return reinterpret_cast<PrefetchVirtualMemoryFn>(
                    GetProcAddress(hKernel, "PrefetchVirtualMemory"));
            }();

            if (s_prefetchFn != nullptr) {
                WIN32_MEMORY_RANGE_ENTRY entry{};
                entry.VirtualAddress = view;
                entry.NumberOfBytes = mapBytes;
                prefetched = (s_prefetchFn(GetCurrentProcess(), 1, &entry, 0) != FALSE);
            }

            if (!prefetched) {
                // 极老系统/虚拟化卷回退路径：按 64KB 步长顺序轻触映射页以引导内核顺序预读
                constexpr size_t kStepBytes = 64u * 1024u;
                const auto* bytes = static_cast<const volatile uint8_t*>(view);
                uint8_t sink = 0;
                for (size_t offset = 0; offset < mapBytes; offset += kStepBytes) {
                    sink ^= bytes[offset];
                }
                sink ^= bytes[mapBytes - 1];
                (void)sink;
                prefetched = true;
            }
            UnmapViewOfFile(view);
        }
        CloseHandle(hMapping);
    }

    CloseHandle(hFile);
    return prefetched;
}

}  // namespace tools3000::core
