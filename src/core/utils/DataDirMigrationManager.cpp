// ─────────────────────────────────────────────────────────────────────────────
// DataDirMigrationManager.cpp — 标准安装模式自定义数据目录预检与两阶段冷迁移实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/DataDirMigrationManager.h"

#include "core/i18n/UiI18n.h"
#include "core/utils/WinUtils.h"

#include <windows.h>
#include <shlobj.h>
#include <tlhelp32.h>

#include <algorithm>
#include <array>
#include <chrono>
#include <cwctype>
#include <fstream>
#include <limits>
#include <string_view>
#include <system_error>
#include <vector>

namespace tools3000::core {

namespace {

constexpr size_t kCopyBufferBytes = 256u * 1024u;
constexpr int kCopyOpenMaxAttempts = 4;
constexpr DWORD kCopyOpenRetrySleepMs = 50u;
constexpr DWORD kSiblingPollIntervalMs = 100u;

std::string localizedReasonText(const char* zh, const char* en) {
    const auto lang = UiI18n::getEffectiveLanguage();
    return (lang == UiLanguage::ZhCN || lang == UiLanguage::ZhTW)
        ? std::string(zh)
        : std::string(en);
}

std::wstring trimWideText(std::wstring text) {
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

std::wstring stripExtendedLocalPrefix(std::wstring pathStr) {
    if (pathStr.size() >= 7 && pathStr.starts_with(L"\\\\?\\") &&
        std::iswalpha(pathStr[4]) && pathStr[5] == L':' &&
        (pathStr[6] == L'\\' || pathStr[6] == L'/')) {
        return pathStr.substr(4);
    }
    return pathStr;
}

std::wstring normalizeComparePathW(std::wstring pathStr) {
    pathStr = stripExtendedLocalPrefix(std::move(pathStr));
    for (wchar_t& ch : pathStr) {
        if (ch == L'/') ch = L'\\';
        ch = static_cast<wchar_t>(std::towlower(ch));
    }
    // 折叠多余连续反斜杠（跳过开头潜在 \\）
    std::wstring collapsed;
    collapsed.reserve(pathStr.size());
    for (size_t i = 0; i < pathStr.size(); ++i) {
        if (i > 0 && pathStr[i] == L'\\' && pathStr[i - 1] == L'\\') {
            continue;
        }
        collapsed.push_back(pathStr[i]);
    }
    while (collapsed.size() > 3 && collapsed.back() == L'\\') {
        collapsed.pop_back();
    }
    return collapsed;
}

bool isUnderOrEqualPrefixW(const std::wstring& candidateNorm, const std::wstring& baseNorm) noexcept {
    if (baseNorm.empty() || candidateNorm.size() < baseNorm.size()) {
        return false;
    }
    if (candidateNorm.compare(0, baseNorm.size(), baseNorm) != 0) {
        return false;
    }
    return candidateNorm.size() == baseNorm.size() || candidateNorm[baseNorm.size()] == L'\\';
}

bool isStrictSubdirectoryW(const std::wstring& candidateNorm, const std::wstring& baseNorm) noexcept {
    if (baseNorm.empty() || candidateNorm.size() <= baseNorm.size()) {
        return false;
    }
    if (candidateNorm.compare(0, baseNorm.size(), baseNorm) != 0) {
        return false;
    }
    return candidateNorm[baseNorm.size()] == L'\\';
}

bool isUncOrNetworkPathW(std::wstring_view raw) noexcept {
    if (raw.size() >= 7 && raw.starts_with(L"\\\\?\\") &&
        std::iswalpha(raw[4]) && raw[5] == L':' && (raw[6] == L'\\' || raw[6] == L'/')) {
        return false;
    }
    return raw.size() >= 2 &&
           ((raw[0] == L'\\' && raw[1] == L'\\') || (raw[0] == L'/' && raw[1] == L'/'));
}

bool isAbsoluteLocalDrivePathW(const std::wstring& raw) noexcept {
    const std::wstring stripped = stripExtendedLocalPrefix(raw);
    return stripped.size() >= 3 &&
           std::iswalpha(stripped[0]) &&
           stripped[1] == L':' &&
           (stripped[2] == L'\\' || stripped[2] == L'/');
}

bool isDriveRootPathW(const std::wstring& raw) noexcept {
    const std::wstring norm = normalizeComparePathW(raw);
    return norm.size() == 3 && std::iswalpha(norm[0]) && norm[1] == L':' && norm[2] == L'\\';
}

bool hasUnresolvedSymlinkOrJunction(const std::filesystem::path& path) noexcept {
    if (path.empty()) {
        return false;
    }
    std::filesystem::path cur = path.lexically_normal();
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

std::wstring queryEnvVarW(const wchar_t* name) {
    const DWORD needed = GetEnvironmentVariableW(name, nullptr, 0);
    if (needed <= 1) {
        return {};
    }
    std::wstring buf(needed, L'\0');
    const DWORD copied = GetEnvironmentVariableW(name, buf.data(), needed);
    if (copied == 0 || copied >= needed) {
        return {};
    }
    buf.resize(copied);
    return buf;
}

std::wstring queryShellFolderW(int csidl) {
    wchar_t buf[MAX_PATH]{};
    if (SUCCEEDED(SHGetFolderPathW(nullptr, csidl, nullptr, 0, buf)) && buf[0] != L'\0') {
        return std::wstring(buf);
    }
    return {};
}

bool isSystemProtectedDirectory(const std::filesystem::path& candidate,
                                const std::filesystem::path& exeDir) {
    const std::wstring norm = normalizeComparePathW(candidate.wstring());
    if (norm.empty()) {
        return true;
    }

    auto addProtectedSubtree = [](std::vector<std::wstring>& out, const std::wstring& raw) {
        if (raw.empty()) return;
        const std::wstring n = normalizeComparePathW(raw);
        if (!n.empty()) out.push_back(n);
        const auto resolved = WinUtils::resolveTrustedDirectoryPath(std::filesystem::path(raw));
        const std::wstring rn = normalizeComparePathW(resolved.wstring());
        if (!rn.empty() && rn != n) out.push_back(rn);
    };

    std::vector<std::wstring> protectedSubtrees;
    wchar_t winDir[MAX_PATH]{};
    const UINT winLen = GetWindowsDirectoryW(winDir, MAX_PATH);
    if (winLen > 0 && winLen < MAX_PATH) {
        addProtectedSubtree(protectedSubtrees, std::wstring(winDir, winLen));
    }
    addProtectedSubtree(protectedSubtrees, queryEnvVarW(L"SystemRoot"));
    addProtectedSubtree(protectedSubtrees, queryShellFolderW(CSIDL_PROGRAM_FILES));
    addProtectedSubtree(protectedSubtrees, queryEnvVarW(L"ProgramFiles"));
    addProtectedSubtree(protectedSubtrees, queryShellFolderW(CSIDL_PROGRAM_FILESX86));
    addProtectedSubtree(protectedSubtrees, queryEnvVarW(L"ProgramFiles(x86)"));
    addProtectedSubtree(protectedSubtrees, queryShellFolderW(CSIDL_COMMON_APPDATA));
    addProtectedSubtree(protectedSubtrees, queryEnvVarW(L"ProgramData"));
    if (!exeDir.empty()) {
        addProtectedSubtree(protectedSubtrees, exeDir.wstring());
    }

    for (const auto& prot : protectedSubtrees) {
        if (isUnderOrEqualPrefixW(norm, prot)) {
            return true;
        }
    }

    // %USERPROFILE% 根目录本身禁止作为数据根目录（其子目录如 Documents\Tools3000Data 允许）
    std::vector<std::wstring> userProfileRoots;
    addProtectedSubtree(userProfileRoots, queryShellFolderW(CSIDL_PROFILE));
    addProtectedSubtree(userProfileRoots, queryEnvVarW(L"USERPROFILE"));
    for (const auto& profileRoot : userProfileRoots) {
        if (norm == profileRoot) {
            return true;
        }
    }

    return false;
}

std::filesystem::path findNearestExistingAncestor(const std::filesystem::path& path) {
    std::error_code ec;
    std::filesystem::path cur = path.lexically_normal();
    while (!cur.empty()) {
        if (std::filesystem::exists(cur, ec) && !ec) {
            return cur;
        }
        ec.clear();
        const auto parent = cur.parent_path();
        if (parent.empty() || parent == cur) {
            break;
        }
        cur = parent;
    }
    return {};
}

/// 零磁盘污染可写性探测：若目标目录尚未创建，仅临时创建缺失层级执行 1 字节写探测后立即逆序删除空目录
bool probeTargetWritableNonPolluting(const std::filesystem::path& targetDir) noexcept {
    try {
        if (targetDir.empty()) {
            return false;
        }
        const std::wstring norm = normalizeComparePathW(targetDir.wstring());
        if (norm.size() <= 3 || !std::iswalpha(norm[0]) || norm[1] != L':' || norm[2] != L'\\') {
            return false;
        }
        const wchar_t rootBuf[4] = {static_cast<wchar_t>(std::towupper(norm[0])), L':', L'\\', L'\0'};
        const UINT driveType = GetDriveTypeW(rootBuf);
        if (driveType == DRIVE_UNKNOWN || driveType == DRIVE_NO_ROOT_DIR || driveType == DRIVE_CDROM) {
            return false;
        }

        std::error_code ec;
        const std::filesystem::path cleanTarget = targetDir.lexically_normal();
        std::vector<std::filesystem::path> createdDirs;

        if (std::filesystem::exists(cleanTarget, ec)) {
            if (ec || !std::filesystem::is_directory(cleanTarget, ec) || ec) {
                return false;
            }
        } else {
            ec.clear();
            std::vector<std::filesystem::path> missingChain;
            std::filesystem::path probe = cleanTarget;
            while (!probe.empty() && !std::filesystem::exists(probe, ec)) {
                ec.clear();
                missingChain.push_back(probe);
                const auto parent = probe.parent_path();
                if (parent.empty() || parent == probe) {
                    return false;
                }
                probe = parent;
            }
            if (ec || probe.empty() || !std::filesystem::is_directory(probe, ec) || ec) {
                return false;
            }

            for (auto it = missingChain.rbegin(); it != missingChain.rend(); ++it) {
                if (!CreateDirectoryW(it->c_str(), nullptr)) {
                    const DWORD err = GetLastError();
                    if (err != ERROR_ALREADY_EXISTS) {
                        for (auto rit = createdDirs.rbegin(); rit != createdDirs.rend(); ++rit) {
                            (void)RemoveDirectoryW(rit->c_str());
                        }
                        return false;
                    }
                } else {
                    createdDirs.push_back(*it);
                }
            }
        }

        const std::wstring probeFileName =
            L".t3k_inspect_probe_" + std::to_wstring(GetCurrentProcessId()) +
            L"_" + std::to_wstring(GetTickCount64()) + L".tmp";
        const std::filesystem::path probeFile = cleanTarget / probeFileName;
        HANDLE hProbe = CreateFileW(
            probeFile.c_str(),
            GENERIC_WRITE,
            0,
            nullptr,
            CREATE_ALWAYS,
            FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_TEMPORARY | FILE_FLAG_DELETE_ON_CLOSE,
            nullptr);
        bool writable = false;
        if (hProbe != INVALID_HANDLE_VALUE) {
            const char byte = '1';
            DWORD written = 0;
            writable = (WriteFile(hProbe, &byte, 1, &written, nullptr) != FALSE) && (written == 1);
            CloseHandle(hProbe);
        }

        for (auto rit = createdDirs.rbegin(); rit != createdDirs.rend(); ++rit) {
            (void)RemoveDirectoryW(rit->c_str());
        }
        return writable;
    } catch (...) {
        return false;
    }
}

bool isTransientLockExtension(const std::filesystem::path& filePath) {
    const std::wstring extLower = WinUtils::toLower(filePath.extension().wstring());
    return extLower == L".lock" || extLower == L".tmp" || extLower == L".shm" || extLower == L".pid";
}

bool isEntryReparsePoint(const std::filesystem::path& p) noexcept {
    const DWORD attrs = GetFileAttributesW(p.c_str());
    return attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0;
}

bool hasExistingTools3000Data(const std::filesystem::path& dir) noexcept {
    std::error_code ec;
    const auto cfgPath = dir / L"config" / L"config.json";
    return std::filesystem::is_regular_file(cfgPath, ec) && !ec &&
           std::filesystem::file_size(cfgPath, ec) > 0 && !ec;
}

bool isDirectoryNonEmpty(const std::filesystem::path& dir) noexcept {
    std::error_code ec;
    if (!std::filesystem::is_directory(dir, ec) || ec) {
        return false;
    }
    auto it = std::filesystem::directory_iterator(
        dir, std::filesystem::directory_options::skip_permission_denied, ec);
    if (ec) {
        return false;
    }
    return it != std::filesystem::directory_iterator{};
}

uint64_t saturatingAddU64(uint64_t a, uint64_t b) noexcept {
    constexpr uint64_t kMax = (std::numeric_limits<uint64_t>::max)();
    return (a > kMax - b) ? kMax : (a + b);
}

uint64_t measureDirectoryTreeBytes(const std::filesystem::path& dir) noexcept {
    uint64_t total = 0;
    std::error_code ec;
    std::vector<std::filesystem::path> stack;
    stack.push_back(dir);
    while (!stack.empty()) {
        const auto cur = std::move(stack.back());
        stack.pop_back();
        if (isEntryReparsePoint(cur)) {
            continue;
        }
        auto it = std::filesystem::directory_iterator(
            cur, std::filesystem::directory_options::skip_permission_denied, ec);
        if (ec) {
            ec.clear();
            continue;
        }
        for (const auto& entry : it) {
            const auto entryPath = entry.path();
            if (isEntryReparsePoint(entryPath)) {
                continue;
            }
            std::error_code stEc;
            if (entry.is_directory(stEc) && !stEc) {
                stack.push_back(entryPath);
            } else if (entry.is_regular_file(stEc) && !stEc) {
                if (isTransientLockExtension(entryPath)) {
                    continue;
                }
                const auto sz = entry.file_size(stEc);
                if (!stEc) {
                    total = saturatingAddU64(total, static_cast<uint64_t>(sz));
                }
            }
        }
    }
    return total;
}

uint64_t measureWhitelistedSourceBytes(const std::filesystem::path& sourceDir) noexcept {
    std::error_code ec;
    if (sourceDir.empty() || !std::filesystem::is_directory(sourceDir, ec) || ec) {
        return 0;
    }
    uint64_t total = 0;
    auto it = std::filesystem::directory_iterator(
        sourceDir, std::filesystem::directory_options::skip_permission_denied, ec);
    if (ec) {
        return 0;
    }
    for (const auto& entry : it) {
        const auto entryPath = entry.path();
        const std::wstring nameLower = WinUtils::toLower(entryPath.filename().wstring());
        if (!WinUtils::isKnownTools3000DataEntry(nameLower)) {
            continue;
        }
        if (isEntryReparsePoint(entryPath)) {
            continue;
        }
        std::error_code stEc;
        if (entry.is_directory(stEc) && !stEc) {
            total = saturatingAddU64(total, measureDirectoryTreeBytes(entryPath));
        } else if (entry.is_regular_file(stEc) && !stEc) {
            if (isTransientLockExtension(entryPath)) {
                continue;
            }
            const auto sz = entry.file_size(stEc);
            if (!stEc) {
                total = saturatingAddU64(total, static_cast<uint64_t>(sz));
            }
        }
    }
    return total;
}

uint64_t queryFreeDiskBytesForPath(const std::filesystem::path& path) noexcept {
    const auto existing = findNearestExistingAncestor(path);
    const std::filesystem::path probe = existing.empty() ? path.root_path() : existing;
    if (probe.empty()) {
        return 0;
    }
    ULARGE_INTEGER freeBytesAvailable{};
    if (!GetDiskFreeSpaceExW(probe.c_str(), &freeBytesAvailable, nullptr, nullptr)) {
        return 0;
    }
    return freeBytesAvailable.QuadPart;
}

bool isCriticalRelativePath(const std::wstring& relLower) noexcept {
    static constexpr std::array<std::wstring_view, 4> kCriticalFiles = {
        L"config\\config.json",
        L"clipboard\\clipboard.db",
        L"todo\\todo.db.json",
        L"todo\\todo.wal.jsonl",
    };
    for (const auto item : kCriticalFiles) {
        if (relLower == item) {
            return true;
        }
    }
    return false;
}

bool isHardDiskFailureError(DWORD err) noexcept {
    return err == ERROR_DISK_FULL ||
           err == ERROR_HANDLE_DISK_FULL ||
           err == ERROR_WRITE_PROTECT ||
           err == ERROR_IO_DEVICE ||
           err == ERROR_CRC ||
           err == ERROR_SECTOR_NOT_FOUND;
}

bool copySingleFileWithShareRetry(const std::filesystem::path& src,
                                  const std::filesystem::path& dst,
                                  uint64_t& outBytesCopied,
                                  DWORD& outLastError) {
    outBytesCopied = 0;
    outLastError = ERROR_SUCCESS;

    std::error_code dirEc;
    std::filesystem::create_directories(dst.parent_path(), dirEc);

    HANDLE hSrc = INVALID_HANDLE_VALUE;
    for (int attempt = 0; attempt < kCopyOpenMaxAttempts; ++attempt) {
        hSrc = CreateFileW(
            src.c_str(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            nullptr,
            OPEN_EXISTING,
            FILE_FLAG_SEQUENTIAL_SCAN,
            nullptr);
        if (hSrc != INVALID_HANDLE_VALUE) {
            break;
        }
        outLastError = GetLastError();
        if (outLastError != ERROR_SHARING_VIOLATION && outLastError != ERROR_LOCK_VIOLATION) {
            return false;
        }
        if (attempt + 1 < kCopyOpenMaxAttempts) {
            Sleep(kCopyOpenRetrySleepMs);
        }
    }
    if (hSrc == INVALID_HANDLE_VALUE) {
        return false;
    }

    struct HandleGuard {
        HANDLE h = INVALID_HANDLE_VALUE;
        ~HandleGuard() noexcept {
            if (h != INVALID_HANDLE_VALUE && h != nullptr) {
                CloseHandle(h);
            }
        }
    } srcGuard{hSrc};

    HANDLE hDst = CreateFileW(
        dst.c_str(),
        GENERIC_WRITE,
        0,
        nullptr,
        CREATE_ALWAYS,
        FILE_ATTRIBUTE_NORMAL,
        nullptr);
    if (hDst == INVALID_HANDLE_VALUE) {
        outLastError = GetLastError();
        return false;
    }
    HandleGuard dstGuard{hDst};

    std::vector<uint8_t> buffer(kCopyBufferBytes);
    uint64_t totalWritten = 0;
    for (;;) {
        DWORD bytesRead = 0;
        if (!ReadFile(hSrc, buffer.data(), static_cast<DWORD>(buffer.size()), &bytesRead, nullptr)) {
            outLastError = GetLastError();
            dstGuard.h = INVALID_HANDLE_VALUE;
            CloseHandle(hDst);
            DeleteFileW(dst.c_str());
            return false;
        }
        if (bytesRead == 0) {
            break;
        }
        DWORD offset = 0;
        while (offset < bytesRead) {
            DWORD bytesWritten = 0;
            if (!WriteFile(hDst, buffer.data() + offset, bytesRead - offset, &bytesWritten, nullptr) ||
                bytesWritten == 0) {
                outLastError = GetLastError();
                dstGuard.h = INVALID_HANDLE_VALUE;
                CloseHandle(hDst);
                DeleteFileW(dst.c_str());
                return false;
            }
            offset += bytesWritten;
            totalWritten += bytesWritten;
        }
    }

    (void)FlushFileBuffers(hDst);
    FILETIME ftCreate{}, ftAccess{}, ftWrite{};
    if (GetFileTime(hSrc, &ftCreate, &ftAccess, &ftWrite)) {
        (void)SetFileTime(hDst, &ftCreate, &ftAccess, &ftWrite);
    }

    outBytesCopied = totalWritten;
    outLastError = ERROR_SUCCESS;
    return true;
}

bool isSiblingHostProcessName(const std::wstring& exeLower) noexcept {
    return exeLower == L"tools3000_gpuihost.exe" ||
           exeLower == L"tools3000_windowkit.exe" ||
           exeLower == L"tools3000_clipboardui.exe";
}

bool hasRunningSiblingHostsInDir(const std::wstring& binDirNorm, DWORD selfPid) noexcept {
    HANDLE snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
    if (snap == INVALID_HANDLE_VALUE) {
        return false;
    }
    PROCESSENTRY32W pe{};
    pe.dwSize = sizeof(pe);
    bool found = false;
    if (Process32FirstW(snap, &pe)) {
        do {
            if (pe.th32ProcessID == 0 || pe.th32ProcessID == selfPid) {
                continue;
            }
            const std::wstring exeLower = WinUtils::toLower(std::wstring(pe.szExeFile));
            if (!isSiblingHostProcessName(exeLower)) {
                continue;
            }
            if (binDirNorm.empty()) {
                found = true;
                break;
            }
            const std::wstring procPath = WinUtils::processPathFromPid(pe.th32ProcessID);
            if (!procPath.empty()) {
                const std::wstring procDirNorm = normalizeComparePathW(
                    std::filesystem::path(procPath).parent_path().wstring());
                if (procDirNorm == binDirNorm) {
                    found = true;
                    break;
                }
            }
        } while (Process32NextW(snap, &pe));
    }
    CloseHandle(snap);
    return found;
}

void waitForParentAndSiblingHostsExit(DWORD parentPid,
                                      const std::filesystem::path& relaunchExe) noexcept {
    const auto deadline = std::chrono::steady_clock::now() +
                          std::chrono::milliseconds(DataDirMigrationManager::kMaxParentWaitMs);
    const DWORD selfPid = GetCurrentProcessId();

    if (parentPid != 0 && parentPid != selfPid) {
        HANDLE hParent = OpenProcess(SYNCHRONIZE, FALSE, parentPid);
        if (hParent != nullptr) {
            const auto now = std::chrono::steady_clock::now();
            if (deadline > now) {
                const DWORD waitMs = static_cast<DWORD>(
                    std::chrono::duration_cast<std::chrono::milliseconds>(deadline - now).count());
                (void)WaitForSingleObject(hParent, waitMs);
            }
            CloseHandle(hParent);
        }
    }

    const std::filesystem::path binDir = !relaunchExe.empty()
        ? relaunchExe.parent_path()
        : WinUtils::getExeDirectory();
    const std::wstring binDirNorm = binDir.empty() ? L"" : normalizeComparePathW(binDir.wstring());

    while (std::chrono::steady_clock::now() < deadline) {
        if (!hasRunningSiblingHostsInDir(binDirNorm, selfPid)) {
            break;
        }
        Sleep(kSiblingPollIntervalMs);
    }
}

void removeDirectoryTreeNoFollowSymlinks(const std::filesystem::path& path) noexcept {
    std::error_code ec;
    const DWORD attrs = GetFileAttributesW(path.c_str());
    if (attrs == INVALID_FILE_ATTRIBUTES) {
        return;
    }
    if ((attrs & FILE_ATTRIBUTE_READONLY) != 0) {
        (void)SetFileAttributesW(path.c_str(), attrs & ~FILE_ATTRIBUTE_READONLY);
    }
    if ((attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0) {
        if ((attrs & FILE_ATTRIBUTE_DIRECTORY) != 0) {
            (void)RemoveDirectoryW(path.c_str());
        } else {
            (void)DeleteFileW(path.c_str());
        }
        return;
    }
    if ((attrs & FILE_ATTRIBUTE_DIRECTORY) == 0) {
        (void)DeleteFileW(path.c_str());
        return;
    }

    auto it = std::filesystem::directory_iterator(
        path, std::filesystem::directory_options::skip_permission_denied, ec);
    if (!ec) {
        std::vector<std::filesystem::path> children;
        for (const auto& entry : it) {
            children.push_back(entry.path());
        }
        for (const auto& child : children) {
            removeDirectoryTreeNoFollowSymlinks(child);
        }
    }
    (void)RemoveDirectoryW(path.c_str());
}

void cleanupWhitelistedSourceEntries(const std::filesystem::path& sourceDir) noexcept {
    std::error_code ec;
    if (sourceDir.empty() || !std::filesystem::is_directory(sourceDir, ec) || ec) {
        return;
    }
    std::vector<std::filesystem::path> targets;
    auto it = std::filesystem::directory_iterator(
        sourceDir, std::filesystem::directory_options::skip_permission_denied, ec);
    if (!ec) {
        for (const auto& entry : it) {
            const auto entryPath = entry.path();
            const std::wstring nameLower = WinUtils::toLower(entryPath.filename().wstring());
            if (WinUtils::isKnownTools3000DataEntry(nameLower)) {
                targets.push_back(entryPath);
            }
        }
    }
    for (const auto& target : targets) {
        removeDirectoryTreeNoFollowSymlinks(target);
    }
    // 仅当源目录 100% 为空时才移除源目录本身（Windows RemoveDirectoryW 天然保证非空不删）
    (void)RemoveDirectoryW(sourceDir.c_str());
}

std::wstring quoteWin32Arg(const std::wstring& s) {
    std::wstring out = L"\"";
    for (wchar_t ch : s) {
        if (ch == L'"') {
            out += L"\\\"";
        } else {
            out += ch;
        }
    }
    out += L"\"";
    return out;
}

void relaunchExecutableCleanEnv(const std::filesystem::path& exePath) noexcept {
    if (exePath.empty()) {
        return;
    }
    std::error_code ec;
    if (!std::filesystem::is_regular_file(exePath, ec) || ec) {
        return;
    }
    // 关键：拉起重启实例前务必清空 TOOLS3000_DATA_ROOT，确保新实例直接从切换后的 HKCU 或默认目录引导
    (void)SetEnvironmentVariableW(L"TOOLS3000_DATA_ROOT", nullptr);

    std::wstring cmdLine = quoteWin32Arg(exePath.wstring());
    std::vector<wchar_t> cmdBuf(cmdLine.begin(), cmdLine.end());
    cmdBuf.push_back(L'\0');

    STARTUPINFOW si{};
    si.cb = sizeof(si);
    PROCESS_INFORMATION pi{};
    const auto workDir = exePath.parent_path();
    BOOL ok = CreateProcessW(
        exePath.c_str(),
        cmdBuf.data(),
        nullptr,
        nullptr,
        FALSE,
        CREATE_BREAKAWAY_FROM_JOB,
        nullptr,
        workDir.empty() ? nullptr : workDir.c_str(),
        &si,
        &pi);
    if (!ok) {
        cmdBuf.assign(cmdLine.begin(), cmdLine.end());
        cmdBuf.push_back(L'\0');
        ZeroMemory(&pi, sizeof(pi));
        ok = CreateProcessW(
            exePath.c_str(),
            cmdBuf.data(),
            nullptr,
            nullptr,
            FALSE,
            0,
            nullptr,
            workDir.empty() ? nullptr : workDir.c_str(),
            &si,
            &pi);
    }
    if (ok) {
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
    }
}

void setReject(DataDirInspectResult& res,
               const char* reasonCode,
               const char* zhMsg,
               const char* enMsg) {
    res.ok = false;
    res.canMigrate = false;
    res.canAdopt = false;
    res.reason = reasonCode;
    res.reasonMessage = localizedReasonText(zhMsg, enMsg);
}

}  // namespace

std::filesystem::path DataDirMigrationManager::defaultResultFilePath() {
    std::error_code ec;
    auto tempDir = std::filesystem::temp_directory_path(ec);
    if (ec || tempDir.empty()) {
        wchar_t buf[MAX_PATH]{};
        const DWORD len = GetTempPathW(MAX_PATH, buf);
        if (len > 0 && len < MAX_PATH) {
            tempDir = std::filesystem::path(std::wstring(buf, len));
        }
    }
    return tempDir / L"Tools3000_migrate_result.json";
}

DataDirInspectResult DataDirMigrationManager::inspectTarget(const DataDirInspectInput& input) {
    DataDirInspectResult res;
    const std::filesystem::path resolvedCurrent = input.currentDir.empty()
        ? WinUtils::getAppDataDirectory()
        : WinUtils::resolveTrustedDirectoryPath(input.currentDir);
    const std::filesystem::path resolvedDefault = input.defaultDir.empty()
        ? WinUtils::getDefaultStandardDataDirectory()
        : WinUtils::resolveTrustedDirectoryPath(input.defaultDir);

    res.currentDir = resolvedCurrent;
    res.sourceBytes = measureWhitelistedSourceBytes(resolvedCurrent);

    // 1. 便携模式严格禁止切换自定义数据目录
    if (input.isPortable) {
        res.rawTargetDir = input.rawTargetDir;
        setReject(res, "portable_mode",
                  "当前处于便携模式，数据已固定保存在程序目录内，无需切换数据目录",
                  "Portable mode keeps data inside the application folder and does not support custom data directories");
        return res;
    }

    std::wstring rawStr = trimWideText(
        (input.resetToDefault && input.rawTargetDir.empty())
            ? resolvedDefault.wstring()
            : input.rawTargetDir.wstring());

    // 2. 非空校验
    if (rawStr.empty()) {
        setReject(res, "empty_path",
                  "请选择有效的目标文件夹路径",
                  "Please select a valid target directory path");
        return res;
    }
    res.rawTargetDir = std::filesystem::path(rawStr);

    // 3. 禁止 UNC 网络共享路径
    if (isUncOrNetworkPathW(rawStr)) {
        setReject(res, "unc_network_path",
                  "不支持将网络共享路径 (UNC) 设为数据目录，请选择本地磁盘文件夹",
                  "Network share (UNC) paths are not supported; please choose a local drive folder");
        return res;
    }

    // 4. 必须为本地绝对路径
    if (!isAbsoluteLocalDrivePathW(rawStr)) {
        setReject(res, "not_absolute",
                  "目标路径必须是包含盘符的完整本地绝对路径",
                  "Target path must be an absolute local path with a drive letter");
        return res;
    }

    // 5. 禁止驱动器根目录 (如 C:\, D:\)
    if (isDriveRootPathW(rawStr)) {
        setReject(res, "drive_root",
                  "不能直接选择磁盘根目录作为数据目录，请选择或新建子文件夹",
                  "Drive roots cannot be used directly; please select or create a subfolder");
        return res;
    }

    const std::filesystem::path rawPath(stripExtendedLocalPrefix(rawStr));
    const std::filesystem::path resolvedTarget = WinUtils::resolveTrustedDirectoryPath(rawPath);

    // 6. 重解析点信任校验（若存在未通过安全校验的符号链接/目录联接则立即阻断）
    if (hasUnresolvedSymlinkOrJunction(resolvedTarget)) {
        setReject(res, "untrusted_reparse",
                  "目标路径包含不受信任的符号链接或目录联接，出于安全考虑已拦截",
                  "Target path contains an untrusted symlink or directory junction and was rejected for safety");
        return res;
    }

    if (isDriveRootPathW(resolvedTarget.wstring())) {
        setReject(res, "drive_root",
                  "不能直接选择磁盘根目录作为数据目录，请选择或新建子文件夹",
                  "Drive roots cannot be used directly; please select or create a subfolder");
        return res;
    }

    // 7. 系统受保护目录与应用自身二进制目录防线
    if (isSystemProtectedDirectory(rawPath, input.exeDir) ||
        isSystemProtectedDirectory(resolvedTarget, input.exeDir)) {
        setReject(res, "system_protected_dir",
                  "不能选择系统受保护目录、程序安装目录或用户主目录根路径",
                  "System-protected directories, the application install folder, and the user profile root are not allowed");
        return res;
    }

    // 8. 当前目录同路径/子目录/父目录循环防线
    const std::wstring normCurrent = normalizeComparePathW(resolvedCurrent.wstring());
    const std::wstring normTarget = normalizeComparePathW(resolvedTarget.wstring());
    if (!normCurrent.empty()) {
        if (normTarget == normCurrent) {
            setReject(res, "same_directory",
                      "目标目录与当前数据目录相同，无需迁移",
                      "Target directory is the same as the current data directory");
            return res;
        }
        if (isStrictSubdirectoryW(normTarget, normCurrent)) {
            setReject(res, "inside_current_dir",
                      "目标目录不能位于当前数据目录内部，请重新选择其他位置",
                      "Target directory cannot be inside the current data directory");
            return res;
        }
        if (isStrictSubdirectoryW(normCurrent, normTarget)) {
            setReject(res, "contains_current_dir",
                      "目标目录不能是当前数据目录的上级父目录",
                      "Target directory cannot be an ancestor of the current data directory");
            return res;
        }
    }

    // 9. 可写性零污染探测
    if (!probeTargetWritableNonPolluting(resolvedTarget)) {
        setReject(res, "not_writable",
                  "目标目录不可访问或缺少写入权限，请检查磁盘状态与目录权限",
                  "Target directory is unreachable or not writable; please check disk availability and permissions");
        return res;
    }

    // 10. 目标目录状态识别（已有 Tools3000 数据 / 非空用户目录自动套子目录 / 空或不存在目录）
    const std::wstring normDefault = normalizeComparePathW(resolvedDefault.wstring());
    const bool isTargetingDefault =
        input.resetToDefault || (!normDefault.empty() && normTarget == normDefault);

    res.hasExistingData = hasExistingTools3000Data(resolvedTarget);
    if (isTargetingDefault) {
        res.requiresSubdir = false;
        res.canAdopt = res.hasExistingData;
        if (res.hasExistingData) {
            res.adoptDir = resolvedTarget;
        }
        res.effectiveTargetDir = resolvedTarget;
    } else if (res.hasExistingData) {
        res.canAdopt = true;
        res.adoptDir = resolvedTarget;
        res.requiresSubdir = false;
        res.effectiveTargetDir = resolvedTarget / kDefaultSubdirName;
    } else if (isDirectoryNonEmpty(resolvedTarget)) {
        res.requiresSubdir = true;
        res.canAdopt = false;
        res.effectiveTargetDir = resolvedTarget / kDefaultSubdirName;
    } else {
        res.requiresSubdir = false;
        res.canAdopt = false;
        res.effectiveTargetDir = resolvedTarget;
    }

    // 11. 剩余磁盘空间检查（要求 >= sourceBytes * 5 / 4 + 64MB）
    res.targetFreeBytes = input.simulatedTargetFreeBytesForTest.has_value()
        ? *input.simulatedTargetFreeBytesForTest
        : queryFreeDiskBytesForPath(resolvedTarget);

    const uint64_t requiredBytes = saturatingAddU64(
        saturatingAddU64(res.sourceBytes, res.sourceBytes / 4ULL),
        kSpaceSafetyMarginBytes);

    if (res.targetFreeBytes < requiredBytes) {
        res.ok = false;
        res.canMigrate = false;
        res.reason = "insufficient_space";
        res.reasonMessage = localizedReasonText(
            "目标磁盘剩余空间不足（需保留至少源数据 1.25 倍加 64 MB 安全余量）",
            "Insufficient free disk space on target drive (requires at least 1.25x source size plus 64 MB margin)");
        return res;
    }

    res.ok = true;
    res.canMigrate = true;
    res.reason.clear();
    res.reasonMessage.clear();
    return res;
}

nlohmann::json DataDirMigrationManager::inspectResultToJson(const DataDirInspectResult& result) {
    return {
        {"ok", result.ok},
        {"reason", result.reason},
        {"reasonMessage", result.reasonMessage},
        {"currentDir", result.currentDir.empty() ? std::string{} : WinUtils::pathToUtf8(result.currentDir)},
        {"rawTargetDir", result.rawTargetDir.empty() ? std::string{} : WinUtils::pathToUtf8(result.rawTargetDir)},
        {"effectiveTargetDir", result.effectiveTargetDir.empty() ? std::string{} : WinUtils::pathToUtf8(result.effectiveTargetDir)},
        {"adoptDir", result.adoptDir.empty() ? std::string{} : WinUtils::pathToUtf8(result.adoptDir)},
        {"hasExistingData", result.hasExistingData},
        {"requiresSubdir", result.requiresSubdir},
        {"canAdopt", result.canAdopt},
        {"canMigrate", result.canMigrate},
        {"sourceBytes", result.sourceBytes},
        {"targetFreeBytes", result.targetFreeBytes},
    };
}

bool DataDirMigrationManager::writeCustomDataDirPointer(
    const std::filesystem::path& targetDir,
    const std::wstring& registrySubKey) {
    if (targetDir.empty()) {
        return false;
    }
    const std::wstring subKey = registrySubKey.empty()
        ? std::wstring(kDefaultRegistrySubKey)
        : registrySubKey;
    HKEY hKey = nullptr;
    const LSTATUS openSt = RegCreateKeyExW(
        HKEY_CURRENT_USER,
        subKey.c_str(),
        0,
        nullptr,
        REG_OPTION_NON_VOLATILE,
        KEY_SET_VALUE,
        nullptr,
        &hKey,
        nullptr);
    if (openSt != ERROR_SUCCESS || !hKey) {
        return false;
    }
    const std::wstring value = targetDir.lexically_normal().wstring();
    const DWORD byteLen = static_cast<DWORD>((value.size() + 1u) * sizeof(wchar_t));
    const LSTATUS setSt = RegSetValueExW(
        hKey,
        kRegistryValueName,
        0,
        REG_SZ,
        reinterpret_cast<const BYTE*>(value.c_str()),
        byteLen);
    (void)RegFlushKey(hKey);
    RegCloseKey(hKey);
    if (setSt == ERROR_SUCCESS && _wcsicmp(subKey.c_str(), kDefaultRegistrySubKey) == 0) {
        WinUtils::invalidateCustomDataDirectoryCache();
    }
    return setSt == ERROR_SUCCESS;
}

bool DataDirMigrationManager::clearCustomDataDirPointer(const std::wstring& registrySubKey) {
    const std::wstring subKey = registrySubKey.empty()
        ? std::wstring(kDefaultRegistrySubKey)
        : registrySubKey;
    HKEY hKey = nullptr;
    const LSTATUS openSt = RegOpenKeyExW(
        HKEY_CURRENT_USER,
        subKey.c_str(),
        0,
        KEY_SET_VALUE,
        &hKey);
    if (openSt == ERROR_FILE_NOT_FOUND) {
        if (_wcsicmp(subKey.c_str(), kDefaultRegistrySubKey) == 0) {
            WinUtils::invalidateCustomDataDirectoryCache();
        }
        return true;
    }
    if (openSt != ERROR_SUCCESS || !hKey) {
        return false;
    }
    const LSTATUS delSt = RegDeleteValueW(hKey, kRegistryValueName);
    (void)RegFlushKey(hKey);
    RegCloseKey(hKey);
    const bool ok = (delSt == ERROR_SUCCESS || delSt == ERROR_FILE_NOT_FOUND);
    if (ok && _wcsicmp(subKey.c_str(), kDefaultRegistrySubKey) == 0) {
        WinUtils::invalidateCustomDataDirectoryCache();
    }
    return ok;
}

std::optional<std::filesystem::path> DataDirMigrationManager::readCustomDataDirPointer(
    const std::wstring& registrySubKey) {
    const std::wstring subKey = registrySubKey.empty()
        ? std::wstring(kDefaultRegistrySubKey)
        : registrySubKey;
    HKEY hKey = nullptr;
    if (RegOpenKeyExW(HKEY_CURRENT_USER, subKey.c_str(), 0, KEY_READ, &hKey) != ERROR_SUCCESS || !hKey) {
        return std::nullopt;
    }
    DWORD valueType = 0;
    DWORD byteLen = 0;
    std::optional<std::filesystem::path> result;
    if (RegQueryValueExW(hKey, kRegistryValueName, nullptr, &valueType, nullptr, &byteLen) == ERROR_SUCCESS &&
        (valueType == REG_SZ || valueType == REG_EXPAND_SZ) &&
        byteLen >= sizeof(wchar_t) && byteLen <= 65536u) {
        std::wstring buf(byteLen / sizeof(wchar_t) + 1u, L'\0');
        DWORD actualBytes = static_cast<DWORD>(buf.size() * sizeof(wchar_t));
        if (RegQueryValueExW(hKey, kRegistryValueName, nullptr, &valueType,
                             reinterpret_cast<LPBYTE>(buf.data()), &actualBytes) == ERROR_SUCCESS) {
            buf.resize(actualBytes / sizeof(wchar_t));
            std::wstring cleaned = trimWideText(std::move(buf));
            if (!cleaned.empty()) {
                result = std::filesystem::path(std::move(cleaned));
            }
        }
    }
    RegCloseKey(hKey);
    return result;
}

bool DataDirMigrationManager::writeJobFile(
    const std::filesystem::path& jobFilePath,
    const DataDirMigrationJob& job) {
    if (jobFilePath.empty()) {
        return false;
    }
    const nlohmann::json j = {
        {"mode", job.mode},
        {"sourceDir", job.sourceDir.empty() ? std::string{} : WinUtils::pathToUtf8(job.sourceDir)},
        {"targetDir", job.targetDir.empty() ? std::string{} : WinUtils::pathToUtf8(job.targetDir)},
        {"parentPid", job.parentPid},
        {"relaunchExe", job.relaunchExe.empty() ? std::string{} : WinUtils::pathToUtf8(job.relaunchExe)},
        {"cleanupSource", job.cleanupSource},
        {"waitForParent", job.waitForParent},
        {"resultFilePath", job.resultFilePath.empty() ? std::string{} : WinUtils::pathToUtf8(job.resultFilePath)},
    };
    return WinUtils::atomicWriteFileWithFlush(jobFilePath.wstring(), j.dump(2));
}

std::optional<DataDirMigrationJob> DataDirMigrationManager::readJobFile(
    const std::filesystem::path& jobFilePath) {
    if (jobFilePath.empty()) {
        return std::nullopt;
    }
    std::ifstream ifs(jobFilePath, std::ios::binary);
    if (!ifs.is_open()) {
        return std::nullopt;
    }
    const std::string raw((std::istreambuf_iterator<char>(ifs)), std::istreambuf_iterator<char>());
    ifs.close();
    if (raw.empty()) {
        return std::nullopt;
    }
    const auto parsed = nlohmann::json::parse(raw, nullptr, false);
    if (parsed.is_discarded() || !parsed.is_object()) {
        return std::nullopt;
    }

    DataDirMigrationJob job;
    job.mode = parsed.value("mode", std::string{});
    if (const std::string s = parsed.value("sourceDir", std::string{}); !s.empty()) {
        job.sourceDir = WinUtils::utf8ToPath(s);
    }
    if (const std::string t = parsed.value("targetDir", std::string{}); !t.empty()) {
        job.targetDir = WinUtils::utf8ToPath(t);
    }
    job.parentPid = parsed.value("parentPid", static_cast<DWORD>(0));
    if (const std::string r = parsed.value("relaunchExe", std::string{}); !r.empty()) {
        job.relaunchExe = WinUtils::utf8ToPath(r);
    }
    job.cleanupSource = parsed.value("cleanupSource", true);
    job.waitForParent = parsed.value("waitForParent", true);
    if (const std::string rf = parsed.value("resultFilePath", std::string{}); !rf.empty()) {
        job.resultFilePath = WinUtils::utf8ToPath(rf);
    }
    return job;
}

bool DataDirMigrationManager::writeResultFile(
    const std::filesystem::path& resultFilePath,
    const DataDirMigrationResult& result) {
    const std::filesystem::path outPath = resultFilePath.empty()
        ? defaultResultFilePath()
        : resultFilePath;
    const nlohmann::json j = {
        {"ok", result.ok},
        {"mode", result.mode},
        {"targetDir", result.targetDir.empty() ? std::string{} : WinUtils::pathToUtf8(result.targetDir)},
        {"errorCode", result.errorCode},
        {"errorMessage", result.errorMessage},
        {"copiedFiles", result.copiedFiles},
        {"copiedBytes", result.copiedBytes},
        {"warnings", result.warnings},
    };
    return WinUtils::atomicWriteFileWithFlush(outPath.wstring(), j.dump(2));
}

std::optional<DataDirMigrationResult> DataDirMigrationManager::readResultFile(
    const std::filesystem::path& resultFilePath) {
    const std::filesystem::path inPath = resultFilePath.empty()
        ? defaultResultFilePath()
        : resultFilePath;
    std::ifstream ifs(inPath, std::ios::binary);
    if (!ifs.is_open()) {
        return std::nullopt;
    }
    const std::string raw((std::istreambuf_iterator<char>(ifs)), std::istreambuf_iterator<char>());
    ifs.close();
    if (raw.empty()) {
        return std::nullopt;
    }
    const auto parsed = nlohmann::json::parse(raw, nullptr, false);
    if (parsed.is_discarded() || !parsed.is_object()) {
        return std::nullopt;
    }

    DataDirMigrationResult res;
    res.ok = parsed.value("ok", false);
    res.mode = parsed.value("mode", std::string{});
    if (const std::string t = parsed.value("targetDir", std::string{}); !t.empty()) {
        res.targetDir = WinUtils::utf8ToPath(t);
    }
    res.errorCode = parsed.value("errorCode", std::string{});
    res.errorMessage = parsed.value("errorMessage", std::string{});
    res.copiedFiles = parsed.value("copiedFiles", uint64_t{0});
    res.copiedBytes = parsed.value("copiedBytes", uint64_t{0});
    if (parsed.contains("warnings") && parsed["warnings"].is_array()) {
        for (const auto& w : parsed["warnings"]) {
            if (w.is_string()) {
                res.warnings.push_back(w.get<std::string>());
            }
        }
    }
    return res;
}

bool DataDirMigrationManager::spawnMigrationWorker(
    const std::filesystem::path& exePath,
    const std::filesystem::path& jobFilePath,
    DWORD* outError) {
    if (outError) *outError = ERROR_SUCCESS;
    if (exePath.empty() || jobFilePath.empty()) {
        if (outError) *outError = ERROR_INVALID_PARAMETER;
        return false;
    }

    const std::wstring cmdLine =
        quoteWin32Arg(exePath.wstring()) +
        L" --migrate-data-dir " +
        quoteWin32Arg(jobFilePath.wstring());
    std::vector<wchar_t> cmdBuf(cmdLine.begin(), cmdLine.end());
    cmdBuf.push_back(L'\0');

    STARTUPINFOW si{};
    si.cb = sizeof(si);
    PROCESS_INFORMATION pi{};
    const auto workDir = exePath.parent_path();

    BOOL created = CreateProcessW(
        exePath.c_str(),
        cmdBuf.data(),
        nullptr,
        nullptr,
        FALSE,
        DETACHED_PROCESS | CREATE_BREAKAWAY_FROM_JOB,
        nullptr,
        workDir.empty() ? nullptr : workDir.c_str(),
        &si,
        &pi);
    if (!created) {
        cmdBuf.assign(cmdLine.begin(), cmdLine.end());
        cmdBuf.push_back(L'\0');
        ZeroMemory(&pi, sizeof(pi));
        created = CreateProcessW(
            exePath.c_str(),
            cmdBuf.data(),
            nullptr,
            nullptr,
            FALSE,
            DETACHED_PROCESS,
            nullptr,
            workDir.empty() ? nullptr : workDir.c_str(),
            &si,
            &pi);
    }
    if (!created) {
        if (outError) *outError = GetLastError();
        return false;
    }
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
    return true;
}

DataDirMigrationResult DataDirMigrationManager::executeMigrationJob(
    const DataDirMigrationJob& job,
    const std::wstring& registrySubKey) {
    DataDirMigrationResult res;
    res.mode = job.mode;
    res.targetDir = job.targetDir;

    const std::filesystem::path resultOutPath = job.resultFilePath.empty()
        ? defaultResultFilePath()
        : job.resultFilePath;

    auto finishAndPersist = [&](bool ok,
                                const char* errCode,
                                const char* zhMsg,
                                const char* enMsg) -> DataDirMigrationResult {
        res.ok = ok;
        if (!ok) {
            res.errorCode = errCode ? errCode : "migration_failed";
            res.errorMessage = (zhMsg && enMsg)
                ? localizedReasonText(zhMsg, enMsg)
                : std::string(res.errorCode);
        } else {
            res.errorCode.clear();
            res.errorMessage.clear();
        }
        (void)writeResultFile(resultOutPath, res);
        if (!job.relaunchExe.empty()) {
            relaunchExecutableCleanEnv(job.relaunchExe);
        }
        return res;
    };

    if (job.mode != "migrate" && job.mode != "adopt" && job.mode != "reset_default") {
        return finishAndPersist(false, "invalid_mode",
                                "不支持的数据目录迁移模式",
                                "Unsupported data directory migration mode");
    }

    // 1. 等待父进程与同目录伴生 UI 宿主优雅退场（最多 15 秒）
    if (job.waitForParent) {
        waitForParentAndSiblingHostsExit(job.parentPid, job.relaunchExe);
    }

    // 校验目标路径基本安全边界
    const std::wstring rawTargetStr = trimWideText(job.targetDir.wstring());
    if (rawTargetStr.empty() || isUncOrNetworkPathW(rawTargetStr) ||
        !isAbsoluteLocalDrivePathW(rawTargetStr) || isDriveRootPathW(rawTargetStr)) {
        return finishAndPersist(false, "invalid_target_path",
                                "目标目录路径无效或不受支持",
                                "Target directory path is invalid or unsupported");
    }

    const std::filesystem::path resolvedTarget =
        WinUtils::resolveTrustedDirectoryPath(std::filesystem::path(stripExtendedLocalPrefix(rawTargetStr)));
    if (hasUnresolvedSymlinkOrJunction(resolvedTarget) || isDriveRootPathW(resolvedTarget.wstring())) {
        return finishAndPersist(false, "untrusted_reparse",
                                "目标路径包含不受信任的重解析点",
                                "Target path contains an untrusted reparse point");
    }
    res.targetDir = resolvedTarget;

    // 2A. adopt 模式：校验 targetDir\config\config.json 有效后原子切换 HKCU，绝不删除原目录
    if (job.mode == "adopt") {
        if (!hasExistingTools3000Data(resolvedTarget)) {
            return finishAndPersist(false, "adopt_config_missing",
                                    "目标目录中未找到有效的 config/config.json，无法直接沿用",
                                    "Valid config/config.json not found in target directory; cannot adopt");
        }
        if (!writeCustomDataDirPointer(resolvedTarget, registrySubKey)) {
            return finishAndPersist(false, "registry_write_failed",
                                    "写入用户注册表自定义数据目录指针失败",
                                    "Failed to write HKCU custom data directory pointer");
        }
        return finishAndPersist(true, "", "", "");
    }

    // 2B. migrate / reset_default 模式：先复制白名单数据 -> 校验关键文件 -> 原子切换 HKCU -> 白名单清理源目录
    const std::filesystem::path resolvedSource = job.sourceDir.empty()
        ? std::filesystem::path{}
        : WinUtils::resolveTrustedDirectoryPath(job.sourceDir);
    if (resolvedSource.empty()) {
        return finishAndPersist(false, "invalid_source_path",
                                "源数据目录无效",
                                "Source data directory is invalid");
    }

    const std::wstring normSource = normalizeComparePathW(resolvedSource.wstring());
    const std::wstring normTarget = normalizeComparePathW(resolvedTarget.wstring());
    if (normSource == normTarget ||
        isStrictSubdirectoryW(normTarget, normSource) ||
        isStrictSubdirectoryW(normSource, normTarget)) {
        return finishAndPersist(false, "overlapping_directories",
                                "源数据目录与目标目录重叠或互为父子目录",
                                "Source and target data directories overlap or contain each other");
    }

    std::error_code dirEc;
    std::filesystem::create_directories(resolvedTarget, dirEc);
    if (!std::filesystem::is_directory(resolvedTarget, dirEc) || dirEc) {
        return finishAndPersist(false, "target_create_failed",
                                "无法创建目标数据目录",
                                "Failed to create target data directory");
    }

    // 枚举并递归复制源目录中全部白名单托管条目
    std::error_code iterEc;
    if (std::filesystem::is_directory(resolvedSource, iterEc) && !iterEc) {
        auto topIt = std::filesystem::directory_iterator(
            resolvedSource, std::filesystem::directory_options::skip_permission_denied, iterEc);
        if (iterEc) {
            return finishAndPersist(false, "source_read_failed",
                                    "无法读取源数据目录内容",
                                    "Failed to enumerate source data directory");
        }

        for (const auto& topEntry : topIt) {
            const auto topPath = topEntry.path();
            const std::wstring topNameLower = WinUtils::toLower(topPath.filename().wstring());
            if (!WinUtils::isKnownTools3000DataEntry(topNameLower)) {
                continue;
            }
            if (isEntryReparsePoint(topPath)) {
                continue;
            }

            std::error_code stEc;
            if (topEntry.is_regular_file(stEc) && !stEc) {
                if (isTransientLockExtension(topPath)) {
                    continue;
                }
                const auto dstFile = resolvedTarget / topPath.filename();
                uint64_t copiedBytes = 0;
                DWORD lastErr = ERROR_SUCCESS;
                if (!copySingleFileWithShareRetry(topPath, dstFile, copiedBytes, lastErr)) {
                    if (isHardDiskFailureError(lastErr)) {
                        return finishAndPersist(false, "disk_full",
                                                "复制数据期间目标磁盘空间不足或发生写入错误，已保持原目录不变",
                                                "Target disk ran out of space or failed during copy; original directory preserved");
                    }
                    res.warnings.push_back(
                        "skipped_locked:" + WinUtils::pathToUtf8(topPath.filename()) +
                        ":err=" + std::to_string(lastErr));
                    continue;
                }
                ++res.copiedFiles;
                res.copiedBytes = saturatingAddU64(res.copiedBytes, copiedBytes);
                continue;
            }

            if (!topEntry.is_directory(stEc) || stEc) {
                continue;
            }

            // 递归遍历白名单子目录（不跟随任何重解析点）
            std::vector<std::filesystem::path> dirStack;
            dirStack.push_back(topPath);
            while (!dirStack.empty()) {
                const auto curDir = std::move(dirStack.back());
                dirStack.pop_back();
                if (isEntryReparsePoint(curDir)) {
                    continue;
                }

                std::error_code relEc;
                const auto relDir = std::filesystem::relative(curDir, resolvedSource, relEc);
                if (!relEc && !relDir.empty()) {
                    std::error_code mkEc;
                    std::filesystem::create_directories(resolvedTarget / relDir, mkEc);
                }

                std::error_code subEc;
                auto subIt = std::filesystem::directory_iterator(
                    curDir, std::filesystem::directory_options::skip_permission_denied, subEc);
                if (subEc) {
                    continue;
                }
                for (const auto& subEntry : subIt) {
                    const auto subPath = subEntry.path();
                    if (isEntryReparsePoint(subPath)) {
                        continue;
                    }
                    std::error_code entryEc;
                    if (subEntry.is_directory(entryEc) && !entryEc) {
                        dirStack.push_back(subPath);
                        continue;
                    }
                    if (!subEntry.is_regular_file(entryEc) || entryEc) {
                        continue;
                    }
                    if (isTransientLockExtension(subPath)) {
                        continue;
                    }

                    std::error_code fRelEc;
                    const auto relFile = std::filesystem::relative(subPath, resolvedSource, fRelEc);
                    if (fRelEc || relFile.empty()) {
                        continue;
                    }
                    std::wstring relLower = WinUtils::toLower(relFile.wstring());
                    std::replace(relLower.begin(), relLower.end(), L'/', L'\\');
                    const bool isCritical = isCriticalRelativePath(relLower);

                    const auto dstFile = resolvedTarget / relFile;
                    uint64_t copiedBytes = 0;
                    DWORD lastErr = ERROR_SUCCESS;
                    if (!copySingleFileWithShareRetry(subPath, dstFile, copiedBytes, lastErr)) {
                        if (isCritical) {
                            return finishAndPersist(false, "critical_copy_failed",
                                                    "复制关键配置或数据库文件失败，已中止迁移并保持原目录不变",
                                                    "Failed to copy critical configuration or database file; migration aborted and original directory preserved");
                        }
                        if (isHardDiskFailureError(lastErr)) {
                            return finishAndPersist(false, "disk_full",
                                                    "复制数据期间目标磁盘空间不足或发生写入错误，已保持原目录不变",
                                                    "Target disk ran out of space or failed during copy; original directory preserved");
                        }
                        res.warnings.push_back(
                            "skipped_locked:" + WinUtils::pathToUtf8(relFile) +
                            ":err=" + std::to_string(lastErr));
                        continue;
                    }
                    ++res.copiedFiles;
                    res.copiedBytes = saturatingAddU64(res.copiedBytes, copiedBytes);
                }
            }
        }
    }

    // 3. 关键数据文件完整性校验（源目录存在的关键文件必须在目标目录存在且字节数严格 1:1 一致）
    static constexpr std::array<const wchar_t*, 4> kVerifyCriticalRelPaths = {
        L"config\\config.json",
        L"clipboard\\clipboard.db",
        L"todo\\todo.db.json",
        L"todo\\todo.wal.jsonl",
    };
    for (const wchar_t* relW : kVerifyCriticalRelPaths) {
        const auto srcCrit = resolvedSource / relW;
        std::error_code srcEc;
        if (!std::filesystem::is_regular_file(srcCrit, srcEc) || srcEc) {
            continue;
        }
        const auto srcSize = std::filesystem::file_size(srcCrit, srcEc);
        if (srcEc) {
            return finishAndPersist(false, "verification_failed",
                                    "关键数据文件校验读取失败，已中止迁移并保持原目录不变",
                                    "Failed to read critical file size during verification; original directory preserved");
        }
        const auto dstCrit = resolvedTarget / relW;
        std::error_code dstEc;
        if (!std::filesystem::is_regular_file(dstCrit, dstEc) || dstEc) {
            return finishAndPersist(false, "verification_failed",
                                    "目标目录缺失关键数据文件，已中止迁移并保持原目录不变",
                                    "Critical file missing in target directory after copy; original directory preserved");
        }
        const auto dstSize = std::filesystem::file_size(dstCrit, dstEc);
        if (dstEc || dstSize != srcSize) {
            return finishAndPersist(false, "verification_failed",
                                    "目标关键数据文件字节校验不一致，已中止迁移并保持原目录不变",
                                    "Critical file size mismatch after copy; original directory preserved");
        }
    }

    // 4. 原子切换 HKCU 注册表指针（此前任一失败绝不触碰注册表）
    const bool pointerSwitched = (job.mode == "reset_default")
        ? clearCustomDataDirPointer(registrySubKey)
        : writeCustomDataDirPointer(resolvedTarget, registrySubKey);
    if (!pointerSwitched) {
        return finishAndPersist(false, "registry_write_failed",
                                "更新用户注册表数据目录指针失败，已保持原目录不变",
                                "Failed to update HKCU data directory pointer; original directory preserved");
    }

    // 5. 安全清理源目录（仅在原子切换成功后，且严格仅清理 Tools3000 白名单条目）
    if (job.cleanupSource) {
        cleanupWhitelistedSourceEntries(resolvedSource);
    }

    return finishAndPersist(true, "", "", "");
}

int DataDirMigrationManager::runWorkerFromJobFile(
    const std::filesystem::path& jobFilePath,
    const std::wstring& registrySubKey) {
    const auto job = readJobFile(jobFilePath);
    std::error_code rmEc;
    if (!jobFilePath.empty()) {
        std::filesystem::remove(jobFilePath, rmEc);
    }
    if (!job.has_value()) {
        DataDirMigrationResult failed;
        failed.ok = false;
        failed.errorCode = "invalid_job_file";
        failed.errorMessage = localizedReasonText(
            "无法读取数据目录迁移任务描述文件",
            "Failed to read data directory migration job file");
        (void)writeResultFile(defaultResultFilePath(), failed);
        return 1;
    }
    const auto res = executeMigrationJob(*job, registrySubKey);
    return res.ok ? 0 : 1;
}

}  // namespace tools3000::core
