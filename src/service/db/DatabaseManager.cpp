#include "DatabaseManager.h"
#include "common/AtomicFile.h"
#include "../DeltaSidecar.h"
#include "../MappedSnapshot.h"
#include "../MftEnumerationPolicy.h"
#include "../MftParser.h"
#include "../SafeMappedRead.h"
#include "../ServiceMemoryPolicy.h"
#include <shlobj.h>
#include <spdlog/spdlog.h>
#include <algorithm>
#include <array>
#include <atomic>
#include <cstddef>
#include <cstring>
#include <cwctype>
#include <filesystem>
#include <limits>
#include <utility>

namespace tools3000::service::db {

namespace {

struct ScopedHandle {
    HANDLE handle = INVALID_HANDLE_VALUE;
    ~ScopedHandle() {
        if (handle && handle != INVALID_HANDLE_VALUE) {
            CloseHandle(handle);
        }
    }
    ScopedHandle() = default;
    explicit ScopedHandle(HANDLE h) : handle(h) {}
    ScopedHandle(const ScopedHandle&) = delete;
    ScopedHandle& operator=(const ScopedHandle&) = delete;
};

struct ScopedMappedView {
    const void* ptr = nullptr;
    ~ScopedMappedView() {
        if (ptr) {
            UnmapViewOfFile(ptr);
        }
    }
    ScopedMappedView() = default;
    explicit ScopedMappedView(const void* p) : ptr(p) {}
    ScopedMappedView(const ScopedMappedView&) = delete;
    ScopedMappedView& operator=(const ScopedMappedView&) = delete;
};

wchar_t toUpperDriveW(wchar_t ch) noexcept {
    return static_cast<wchar_t>(std::towupper(static_cast<wint_t>(ch)));
}

wchar_t toUpperDriveChar(char ch) noexcept {
    return static_cast<wchar_t>(
        std::towupper(static_cast<wint_t>(static_cast<unsigned char>(ch))));
}

bool isCurrentProcessLocalSystemDb() noexcept {
    SID_IDENTIFIER_AUTHORITY ntAuthority = SECURITY_NT_AUTHORITY;
    PSID localSystemSid = nullptr;
    if (!AllocateAndInitializeSid(
            &ntAuthority, 1, SECURITY_LOCAL_SYSTEM_RID,
            0, 0, 0, 0, 0, 0, 0, &localSystemSid)) {
        return false;
    }
    BOOL isMember = FALSE;
    const BOOL ok = CheckTokenMembership(nullptr, localSystemSid, &isMember);
    FreeSid(localSystemSid);
    return ok != FALSE && isMember != FALSE;
}

std::filesystem::path getCurrentModuleExeDirectory() {
    std::vector<wchar_t> buffer(MAX_PATH, L'\0');
    while (buffer.size() <= 32768) {
        SetLastError(ERROR_SUCCESS);
        const DWORD copied = GetModuleFileNameW(
            nullptr, buffer.data(), static_cast<DWORD>(buffer.size()));
        if (copied == 0) {
            return {};
        }
        if (copied < buffer.size() - 1 && GetLastError() != ERROR_INSUFFICIENT_BUFFER) {
            return std::filesystem::path(std::wstring(buffer.data(), copied)).parent_path();
        }
        if (buffer.size() >= 32768) {
            return std::filesystem::path(std::wstring(buffer.data(), copied)).parent_path();
        }
        buffer.resize(buffer.size() * 2, L'\0');
    }
    return {};
}

std::filesystem::path resolvePortableServiceDataRoot() {
    std::error_code ec;
    const bool isLocalSystem = isCurrentProcessLocalSystemDb();

    // 1. 优先环境变量 TOOLS3000_DATA_ROOT（仅接受绝对路径；LocalSystem 下仍拒绝重解析点）
    const DWORD envLen = GetEnvironmentVariableW(L"TOOLS3000_DATA_ROOT", nullptr, 0);
    if (envLen > 1) {
        std::vector<wchar_t> envBuf(envLen, L'\0');
        const DWORD copied = GetEnvironmentVariableW(L"TOOLS3000_DATA_ROOT", envBuf.data(), envLen);
        if (copied > 0 && copied < envLen) {
            std::wstring raw(envBuf.data(), copied);
            while (!raw.empty() && std::iswspace(raw.front())) raw.erase(raw.begin());
            while (!raw.empty() && std::iswspace(raw.back())) raw.pop_back();
            const std::filesystem::path envPath(raw);
            if (!raw.empty() && envPath.is_absolute()) {
                if (!isLocalSystem || !tools3000::common::pathContainsReparsePoint(envPath.wstring())) {
                    return envPath;
                }
            }
        }
    }

    // 2. 其次检测当前可执行文件同级目录便携标记（与 WinUtilsPaths.cpp 100% 对齐）
    const std::filesystem::path exeDir = getCurrentModuleExeDirectory();
    if (!exeDir.empty()) {
        std::filesystem::path portableDir;
        if (std::filesystem::is_directory(exeDir / L".tools3000", ec)) {
            portableDir = exeDir / L".tools3000";
        } else {
            ec.clear();
            if (std::filesystem::is_directory(exeDir / L"data", ec)) {
                portableDir = exeDir / L"data";
            } else {
                ec.clear();
                if (std::filesystem::is_directory(exeDir / L"portable_data", ec)) {
                    portableDir = exeDir / L"portable_data";
                } else {
                    ec.clear();
                    if (std::filesystem::is_regular_file(exeDir / L"portable.flag", ec) &&
                        !std::filesystem::exists(exeDir / L"unins000.exe", ec)) {
                        portableDir = exeDir / L"data";
                    }
                }
            }
        }
        if (!portableDir.empty()) {
            if (!isLocalSystem || !tools3000::common::pathContainsReparsePoint(portableDir.wstring())) {
                return portableDir;
            }
        }
    }
    return {};
}

std::wstring getDefaultDbPath() {
    const std::filesystem::path portableRoot = resolvePortableServiceDataRoot();
    if (!portableRoot.empty()) {
        const std::wstring dirStr = portableRoot.wstring();
        if (tools3000::common::ensureDirectorySafeNoReparse(dirStr)) {
            return (portableRoot / L"Tools3000.db").wstring();
        }
        if (!isCurrentProcessLocalSystemDb()) {
            std::error_code ec;
            std::filesystem::create_directories(portableRoot, ec);
            if (!ec) {
                return (portableRoot / L"Tools3000.db").wstring();
            }
        }
    }

    wchar_t appData[MAX_PATH]{};
    if (SUCCEEDED(SHGetFolderPathW(NULL, CSIDL_APPDATA, NULL, 0, appData))) {
        std::wstring dir = std::wstring(appData) + L"\\Tools3000";
        CreateDirectoryW(dir.c_str(), NULL);
        return dir + L"\\Tools3000.db";
    }
    return L".\\Tools3000.db";
}

std::wstring normalizeFinalDosPath(std::wstring rawFinal) {
    if (rawFinal.starts_with(L"\\\\?\\UNC\\")) {
        return L"\\\\" + rawFinal.substr(8);
    }
    if (rawFinal.size() >= 7 && rawFinal.starts_with(L"\\\\?\\") &&
        std::iswalpha(rawFinal[4]) && rawFinal[5] == L':' && rawFinal[6] == L'\\' &&
        (rawFinal.size() - 4) < MAX_PATH) {
        return rawFinal.substr(4);
    }
    return rawFinal;
}

std::wstring toLowerNormalizedDir(std::wstring pathStr) {
    pathStr = normalizeFinalDosPath(std::move(pathStr));
    for (wchar_t& ch : pathStr) {
        if (ch == L'/') ch = L'\\';
        ch = static_cast<wchar_t>(std::towlower(static_cast<wint_t>(ch)));
    }
    while (pathStr.size() > 3 && !pathStr.empty() && pathStr.back() == L'\\') {
        pathStr.pop_back();
    }
    return pathStr;
}

bool isUnderWindowsDirectory(const std::wstring& normPathLower) noexcept {
    wchar_t winDir[MAX_PATH]{};
    const UINT len = GetWindowsDirectoryW(winDir, MAX_PATH);
    if (len == 0 || len >= MAX_PATH) {
        return false;
    }
    const std::wstring normWin = toLowerNormalizedDir(std::wstring(winDir, len));
    if (normWin.empty() || normPathLower.size() < normWin.size()) {
        return false;
    }
    if (normPathLower.compare(0, normWin.size(), normWin) != 0) {
        return false;
    }
    return normPathLower.size() == normWin.size() || normPathLower[normWin.size()] == L'\\';
}

bool queryFinalPhysicalDirectory(const std::filesystem::path& existingDir, std::wstring& outPhysicalDir) {
    outPhysicalDir.clear();
    ScopedHandle hDir(CreateFileW(
        existingDir.c_str(),
        FILE_READ_ATTRIBUTES,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        nullptr,
        OPEN_EXISTING,
        FILE_FLAG_BACKUP_SEMANTICS,
        nullptr));
    if (hDir.handle == INVALID_HANDLE_VALUE) {
        return false;
    }
    const DWORD required = GetFinalPathNameByHandleW(
        hDir.handle, nullptr, 0, FILE_NAME_NORMALIZED | VOLUME_NAME_DOS);
    if (required == 0 || required > 32768) {
        return false;
    }
    std::wstring buf(required, L'\0');
    const DWORD written = GetFinalPathNameByHandleW(
        hDir.handle, buf.data(), required, FILE_NAME_NORMALIZED | VOLUME_NAME_DOS);
    if (written == 0 || written >= required) {
        return false;
    }
    buf.resize(written);
    outPhysicalDir = normalizeFinalDosPath(std::move(buf));
    return !outPhysicalDir.empty();
}

bool writeAll(HANDLE file, const void* data, std::size_t bytes) {
    if (file == INVALID_HANDLE_VALUE || (bytes > 0 && data == nullptr)) return false;
    const auto* cursor = static_cast<const std::byte*>(data);
    constexpr std::size_t WriteChunkBytes = 16u * 1024u * 1024u;
    std::size_t remaining = bytes;
    while (remaining > 0) {
        const DWORD requested = static_cast<DWORD>((std::min)(remaining, WriteChunkBytes));
        DWORD written = 0;
        if (!WriteFile(file, cursor, requested, &written, nullptr) || written == 0) return false;
        cursor += written;
        remaining -= written;
    }
    return true;
}

bool writeAllTracked(HANDLE file, const void* data, std::size_t bytes, uint64_t& fileOffset) {
    if (!writeAll(file, data, bytes)) return false;
    fileOffset += static_cast<uint64_t>(bytes);
    return true;
}

bool alignFileTo8(HANDLE file, uint64_t& fileOffset) {
    const uint64_t pad = (8ULL - (fileOffset & 7ULL)) & 7ULL;
    if (pad == 0) return true;
    static constexpr std::array<uint8_t, 8> kZeros{};
    return writeAllTracked(file, kZeros.data(), static_cast<std::size_t>(pad), fileOffset);
}

uint64_t queryExistingFileSize(const std::wstring& filePath) noexcept {
    if (filePath.empty()) return 0ULL;
    WIN32_FILE_ATTRIBUTE_DATA attr{};
    if (!GetFileAttributesExW(filePath.c_str(), GetFileExInfoStandard, &attr)) return 0ULL;
    if ((attr.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0) return 0ULL;
    return (static_cast<uint64_t>(attr.nFileSizeHigh) << 32) | attr.nFileSizeLow;
}

void cleanupStaleSnapshotFiles(const std::wstring& dbPath) noexcept {
    if (dbPath.empty()) return;
    const size_t lastSlash = dbPath.find_last_of(L"\\/");
    const std::wstring parentDir = (lastSlash != std::wstring::npos) ? dbPath.substr(0, lastSlash) : L".";
    const std::wstring pattern = dbPath + L".old.*";
    WIN32_FIND_DATAW findData{};
    HANDLE hFind = FindFirstFileW(pattern.c_str(), &findData);
    if (hFind == INVALID_HANDLE_VALUE) return;
    do {
        if ((findData.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0) continue;
        const std::wstring candidate = parentDir + L"\\" + findData.cFileName;
        if (!tools3000::common::pathContainsReparsePoint(candidate)) {
            DeleteFileW(candidate.c_str());
        }
    } while (FindNextFileW(hFind, &findData));
    FindClose(hFind);
}

uint32_t computeHashSlotCapacityV3(uint32_t recordCount) noexcept {
    if (recordCount == 0) return 0u;
    const size_t minSlots = tools3000::service::FileIndexStore::minSlotsForLive(recordCount);
    size_t cap = 1024u;
    while (cap < minSlots) {
        if (cap > (static_cast<size_t>((std::numeric_limits<uint32_t>::max)()) >> 1)) {
            return 0u;
        }
        cap <<= 1;
    }
    return static_cast<uint32_t>(cap);
}

}  // namespace

DatabaseManager& DatabaseManager::instance() {
    static DatabaseManager s_mgr;
    return s_mgr;
}

DatabaseManager::DatabaseManager() {
    init();
}

DatabaseManager::~DatabaseManager() {
}

std::wstring DatabaseManager::canonicalizeSnapshotPath(const std::wstring& rawDbPath) {
    if (rawDbPath.empty()) {
        return rawDbPath;
    }
    try {
        std::filesystem::path parsed(rawDbPath);
        const std::filesystem::path fileName = parsed.filename();
        if (fileName.empty()) {
            return rawDbPath;
        }
        std::filesystem::path parentDir = parsed.parent_path();
        if (parentDir.empty()) {
            parentDir = L".";
        }

        // 向上定位最近存在的祖先目录（支持首次启动子目录尚未创建，同时展开上层 Scoop/OneDrive/漫游 Junction）
        std::filesystem::path probe = parentDir.lexically_normal();
        std::vector<std::filesystem::path> missingTail;
        std::error_code ec;
        while (!probe.empty() && !std::filesystem::exists(probe, ec)) {
            ec.clear();
            const std::filesystem::path up = probe.parent_path();
            if (up.empty() || up == probe) {
                return rawDbPath;
            }
            if (!probe.filename().empty()) {
                missingTail.push_back(probe.filename());
            }
            probe = up;
        }
        if (ec || probe.empty() || !std::filesystem::is_directory(probe, ec) || ec) {
            return rawDbPath;
        }

        std::wstring physicalDir;
        if (!queryFinalPhysicalDirectory(probe, physicalDir)) {
            return rawDbPath;
        }

        const std::wstring probeLower = toLowerNormalizedDir(probe.wstring());
        const std::wstring physicalLower = toLowerNormalizedDir(physicalDir);
        const bool traversedReparse = (probeLower != physicalLower);
        if (traversedReparse) {
            // CRIT-05 安全护栏：拒绝经由重解析点跳转到 %SystemRoot%，且 LocalSystem 不跟随外部重解析点
            if (isCurrentProcessLocalSystemDb() || isUnderWindowsDirectory(physicalLower)) {
                spdlog::warn("DatabaseManager rejected unsafe reparse redirection for snapshot directory");
                return rawDbPath;
            }
        }

        std::filesystem::path result(physicalDir);
        for (auto it = missingTail.rbegin(); it != missingTail.rend(); ++it) {
            result /= *it;
        }
        result /= fileName;
        return result.wstring();
    } catch (...) {
        return rawDbPath;
    }
}

size_t DatabaseManager::cleanupOrphanSnapshotTempFiles(
    const std::wstring& dbPath,
    uint64_t minAgeSeconds,
    uint64_t* outReclaimedBytes) noexcept {
    if (outReclaimedBytes) *outReclaimedBytes = 0ULL;
    if (dbPath.empty()) return 0u;

    const size_t lastSlash = dbPath.find_last_of(L"\\/");
    const std::wstring parentDir = (lastSlash != std::wstring::npos) ? dbPath.substr(0, lastSlash) : L".";
    const std::wstring_view dbFileName = (lastSlash != std::wstring::npos)
        ? std::wstring_view(dbPath).substr(lastSlash + 1)
        : std::wstring_view(dbPath);
    if (dbFileName.empty()) return 0u;

    FILETIME nowFt{};
    GetSystemTimeAsFileTime(&nowFt);
    ULARGE_INTEGER nowUli{};
    nowUli.LowPart = nowFt.dwLowDateTime;
    nowUli.HighPart = nowFt.dwHighDateTime;
    const uint64_t nowTicks = nowUli.QuadPart;

    const std::wstring pattern = dbPath + L".*.tmp";
    WIN32_FIND_DATAW findData{};
    HANDLE hFind = FindFirstFileW(pattern.c_str(), &findData);
    if (hFind == INVALID_HANDLE_VALUE) return 0u;

    size_t removedCount = 0u;
    uint64_t reclaimedBytes = 0ULL;
    do {
        if ((findData.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)) != 0) {
            continue;
        }
        ULARGE_INTEGER writeUli{};
        writeUli.LowPart = findData.ftLastWriteTime.dwLowDateTime;
        writeUli.HighPart = findData.ftLastWriteTime.dwHighDateTime;
        const uint64_t ageSeconds = (nowTicks >= writeUli.QuadPart)
            ? ((nowTicks - writeUli.QuadPart) / 10000000ULL)
            : 0ULL;
        if (!tools3000::service::shouldPurgeOrphanSnapshotTempFile(
                findData.cFileName, dbFileName, ageSeconds, minAgeSeconds)) {
            continue;
        }
        const std::wstring candidate = parentDir + L"\\" + findData.cFileName;
        if (!tools3000::common::pathContainsReparsePoint(candidate) && DeleteFileW(candidate.c_str())) {
            ++removedCount;
            reclaimedBytes += (static_cast<uint64_t>(findData.nFileSizeHigh) << 32) | findData.nFileSizeLow;
        }
    } while (FindNextFileW(hFind, &findData));
    FindClose(hFind);

    if (outReclaimedBytes) *outReclaimedBytes = reclaimedBytes;
    if (removedCount > 0) {
        spdlog::info("DatabaseManager purged {} orphan snapshot temp file(s), reclaimed {} bytes",
                     removedCount, reclaimedBytes);
    }
    return removedCount;
}

void DatabaseManager::init(const std::wstring& customDbPath) {
    std::wstring resolvedPath;
    {
        std::lock_guard<std::mutex> lock(m_pathMutex);
        if (!customDbPath.empty()) {
            m_dbPath = canonicalizeSnapshotPath(customDbPath);
        } else {
            m_dbPath = canonicalizeSnapshotPath(getDefaultDbPath());
        }
        resolvedPath = m_dbPath;
    }
    cleanupStaleSnapshotFiles(resolvedPath);
    cleanupOrphanSnapshotTempFiles(resolvedPath);
    cleanupOrphanSnapshotTempFiles(delta_v1::resolveDeltaSidecarPath(resolvedPath));
}

bool DatabaseManager::removeDeltaSidecar(const std::wstring& dbPath) noexcept {
    if (dbPath.empty()) return false;
    const std::wstring deltaPath = delta_v1::resolveDeltaSidecarPath(dbPath);
    if (deltaPath.empty() || tools3000::common::pathContainsReparsePoint(deltaPath)) {
        return false;
    }
    if (GetFileAttributesW(deltaPath.c_str()) == INVALID_FILE_ATTRIBUTES) {
        return false;
    }
    return DeleteFileW(deltaPath.c_str()) != FALSE;
}

uint64_t DatabaseManager::getDeltaSidecarSizeBytes() const noexcept {
    const std::wstring dbPath = getDbPath();
    if (dbPath.empty()) return 0ULL;
    return queryExistingFileSize(delta_v1::resolveDeltaSidecarPath(dbPath));
}

std::wstring DatabaseManager::getDbPath() const {
    std::lock_guard<std::mutex> lock(m_pathMutex);
    return m_dbPath;
}

DbStats DatabaseManager::getStats() const {
    const std::wstring dbPath = getDbPath();
    DbStats stats;
    stats.dbPath = dbPath;
    if (dbPath.empty()) return stats;

    WIN32_FILE_ATTRIBUTE_DATA attr{};
    if (GetFileAttributesExW(dbPath.c_str(), GetFileExInfoStandard, &attr)) {
        stats.exists = true;
        stats.fileSize = (static_cast<uint64_t>(attr.nFileSizeHigh) << 32) | attr.nFileSizeLow;

        ULARGE_INTEGER uli;
        uli.LowPart = attr.ftLastWriteTime.dwLowDateTime;
        uli.HighPart = attr.ftLastWriteTime.dwHighDateTime;
        stats.timestamp = uli.QuadPart;

        // 快速读取头部的 totalRecords（不与 loadSnapshot/saveSnapshot 争抢 m_ioMutex，杜绝阻塞 getDbStats IPC）
        ScopedHandle hFile(CreateFileW(
            dbPath.c_str(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            nullptr,
            OPEN_EXISTING,
            0,
            nullptr));
        if (hFile.handle != INVALID_HANDLE_VALUE) {
            DbHeader header{};
            DWORD bytesRead = 0;
            if (ReadFile(hFile.handle, &header, sizeof(header), &bytesRead, nullptr) && bytesRead == sizeof(header)) {
                const bool validV3 = header.magic == snapshot_v3::kDbMagicV3 && header.version == snapshot_v3::kDbVersionV3;
                const bool validV2 = header.magic == 0x3230424459534145ULL && header.version == 2;
                const bool validV1 = header.magic == 0x3130424459534145ULL && header.version == 1;
                if (validV3 || validV2 || validV1) {
                    stats.totalRecords = header.totalRecords;
                    stats.volumeCount = header.volumeCount;
                }
            }
        }
    }
    return stats;
}

bool DatabaseManager::saveSnapshot(const std::vector<MftParser*>& parsers) {
    struct SavedVolumeMeta {
        MftParser* parser = nullptr;
        char driveLetter = 0;
        size_t dirIndex = 0;
        uint64_t exportedGeneration = 0;
        uint64_t exportedUsn = 0;
    };
    std::vector<std::pair<MftParser*, uint64_t>> postSwapCatchUps;

    {
        std::lock_guard<std::mutex> ioLock(m_ioMutex);
        std::wstring dbPath = getDbPath();
        if (dbPath.empty() || parsers.empty()) {
            spdlog::warn("saveSnapshot skipped: dbPath is empty or parser list is empty");
            return false;
        }

        // 先将目标快照路径规范化为无重解析点的真实物理路径（兼容 Scoop / OneDrive / 企业漫游目录）
        const std::wstring canonicalPath = canonicalizeSnapshotPath(dbPath);
        if (!canonicalPath.empty() && canonicalPath != dbPath) {
            dbPath = canonicalPath;
            std::lock_guard<std::mutex> pathLock(m_pathMutex);
            m_dbPath = canonicalPath;
        }
        cleanupOrphanSnapshotTempFiles(dbPath);

        // 允许先保存「已完成初始扫描的卷子集」（只要至少有 1 卷完成即落盘，不被单个慢机械盘或脱机盘拖死全部 SSD 缓存）
        std::vector<MftParser*> activeParsers;
        activeParsers.reserve(parsers.size());
        size_t skippedPendingVolumes = 0;
        bool anyVolumeFailedRebuild = false;
        for (auto* parser : parsers) {
            if (!parser || parser->isExternalFolderVolume()) continue;
            if (parser->lastEnumerateFailed()) {
                anyVolumeFailedRebuild = true;
            }
            if (!parser->isInitialScanDone()) {
                ++skippedPendingVolumes;
                continue;
            }
            activeParsers.push_back(parser);
        }
        const uint64_t existingDbSizeBytes = queryExistingFileSize(dbPath);
        if (anyVolumeFailedRebuild &&
            tools3000::service::shouldBlockEmptySnapshotOverwrite(0u, existingDbSizeBytes, anyVolumeFailedRebuild)) {
            spdlog::warn("saveSnapshot blocked: one or more volumes failed rebuild; preserving existing snapshot ({} bytes)",
                         existingDbSizeBytes);
            return false;
        }
        if (activeParsers.empty()) {
            spdlog::warn("saveSnapshot skipped: no volume has completed initial scan yet (pendingVolumes={})",
                         skippedPendingVolumes);
            return false;
        }
        if (activeParsers.size() > snapshot_v3::kMaxVolumesV3) {
            spdlog::warn("saveSnapshot aborted: active volume count {} exceeds max {}",
                         activeParsers.size(), snapshot_v3::kMaxVolumesV3);
            return false;
        }
        if (skippedPendingVolumes > 0) {
            spdlog::info("saveSnapshot persisting completed volume subset (readyVolumes={}, pendingVolumes={})",
                         activeParsers.size(), skippedPendingVolumes);
        }

        // 落盘快照前强制合并各卷冷态待处理 USN 变更，确保快照内容与推进后的 lastUsn 严格一致
        for (auto* parser : activeParsers) {
            parser->flushPendingUsnChanges();
        }

        // Reparse-point defense (`CRIT-05`): verify parent chain and target file are non-reparse.
        const size_t lastSlash = dbPath.find_last_of(L"\\/");
        if (lastSlash != std::wstring::npos) {
            const std::wstring parentDir = dbPath.substr(0, lastSlash);
            if (!parentDir.empty() && !tools3000::common::ensureDirectorySafeNoReparse(parentDir)) {
                spdlog::warn("saveSnapshot failed: ensureDirectorySafeNoReparse rejected parent directory (err={})",
                             GetLastError());
                return false;
            }
        }
        if (tools3000::common::pathContainsReparsePoint(dbPath)) {
            spdlog::warn("saveSnapshot failed: target dbPath still contains a reparse point");
            return false;
        }

        static std::atomic<uint64_t> s_tmpSequence{0};
        const uint64_t seq = s_tmpSequence.fetch_add(1, std::memory_order_relaxed) + 1;
        const std::wstring uniqueSuffix =
            L"." + std::to_wstring(GetCurrentProcessId()) +
            L"_" + std::to_wstring(GetTickCount64()) +
            L"_" + std::to_wstring(seq);
        const std::wstring tmpPath = dbPath + uniqueSuffix + L".tmp";
        if (tools3000::common::pathContainsReparsePoint(tmpPath)) {
            spdlog::warn("saveSnapshot failed: temporary snapshot path contains a reparse point");
            return false;
        }

        HANDLE hFile = CreateFileW(
            tmpPath.c_str(),
            GENERIC_WRITE,
            0,
            nullptr,
            CREATE_ALWAYS,
            FILE_ATTRIBUTE_NORMAL | FILE_FLAG_SEQUENTIAL_SCAN | FILE_FLAG_OPEN_REPARSE_POINT,
            nullptr);
        if (hFile == INVALID_HANDLE_VALUE) {
            spdlog::warn("saveSnapshot failed: CreateFileW for temp snapshot failed (err={})", GetLastError());
            return false;
        }
        if (GetFileType(hFile) != FILE_TYPE_DISK) {
            spdlog::warn("saveSnapshot failed: temp snapshot handle is not FILE_TYPE_DISK");
            CloseHandle(hFile);
            DeleteFileW(tmpPath.c_str());
            return false;
        }
        BY_HANDLE_FILE_INFORMATION tmpInfo{};
        if (!GetFileInformationByHandle(hFile, &tmpInfo) ||
            (tmpInfo.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0 ||
            (tmpInfo.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0) {
            spdlog::warn("saveSnapshot failed: temp snapshot handle failed attribute/reparse validation (err={})",
                         GetLastError());
            CloseHandle(hFile);
            DeleteFileW(tmpPath.c_str());
            return false;
        }

        const auto failSave = [&](const char* stage, DWORD errCode) {
            spdlog::warn("saveSnapshot failed at stage '{}' (err={})", stage ? stage : "unknown", errCode);
            if (hFile != INVALID_HANDLE_VALUE) {
                CloseHandle(hFile);
                hFile = INVALID_HANDLE_VALUE;
            }
            DeleteFileW(tmpPath.c_str());
            return false;
        };

        snapshot_v3::DbHeaderV3 header{};
        header.magic = snapshot_v3::kDbMagicV3;
        header.version = snapshot_v3::kDbVersionV3;
        header.volumeCount = static_cast<uint32_t>(activeParsers.size());
        FILETIME ft{};
        GetSystemTimeAsFileTime(&ft);
        ULARGE_INTEGER uli{};
        uli.LowPart = ft.dwLowDateTime;
        uli.HighPart = ft.dwHighDateTime;
        header.timestamp = uli.QuadPart;
        header.totalRecords = 0;
        header.fileSizeBytes = 0;

        std::vector<snapshot_v3::DbVolumeDirectoryV3> volDirs(activeParsers.size());
        uint64_t fileOffset = 0;
        if (!writeAllTracked(hFile, &header, sizeof(header), fileOffset)) {
            return failSave("write_initial_header", GetLastError());
        }
        if (!writeAllTracked(hFile, volDirs.data(),
                             volDirs.size() * sizeof(snapshot_v3::DbVolumeDirectoryV3), fileOffset)) {
            return failSave("write_initial_volume_directory", GetLastError());
        }

        uint64_t totalRecordsAll = 0;
        const bool dbFileOnHdd =
            (dbPath.size() >= 2 && dbPath[1] == L':' && dbPath[0] <= 0x7F)
                ? MftParser::isDriveRotationalDisk(static_cast<char>(dbPath[0]))
                : false;

        // 机械盘后台快照平滑限速：每写 4 MiB 让出 12ms，避免 5400/7200rpm 机械盘队列飙到 90%+ 卡顿
        static constexpr uint64_t kHddYieldIntervalBytes = 4ULL * 1024ULL * 1024ULL;
        static constexpr DWORD kHddYieldSleepMs = 12;

        std::vector<SavedVolumeMeta> savedVolumes;
        savedVolumes.reserve(activeParsers.size());

        for (size_t vIdx = 0; vIdx < activeParsers.size(); ++vIdx) {
            MftParser* parser = activeParsers[vIdx];
            const bool isHdd = tools3000::service::ServiceStoragePolicy::shouldThrottleSnapshotWrite(
                dbFileOnHdd, parser->isRotationalDisk());
            uint64_t hddWrittenSinceYield = 0;

            auto writeChunkWithThrottle = [&](const void* data, size_t bytes) -> bool {
                if (bytes == 0) return true;
                if (!writeAllTracked(hFile, data, bytes, fileOffset)) return false;
                if (isHdd) {
                    hddWrittenSinceYield += bytes;
                    if (hddWrittenSinceYield >= kHddYieldIntervalBytes) {
                        hddWrittenSinceYield = 0;
                        Sleep(kHddYieldSleepMs);
                    }
                }
                return true;
            };

            SavedVolumeMeta meta{};
            meta.parser = parser;
            meta.driveLetter = static_cast<char>(toUpperDriveChar(parser->getDriveLetter()));
            meta.dirIndex = vIdx;
            snapshot_v3::DbVolumeDirectoryV3 dir{};
            dir.driveLetter = static_cast<uint16_t>(toUpperDriveChar(parser->getDriveLetter()));
            dir.usnJournalId = tools3000::service::getMftParserUsnJournalId(parser);
            if (parser->hasVolumeGuidBytes()) {
                snapshot_v3::setDirectoryVolumeGuid(dir, parser->getVolumeGuidBytes());
            }

            const bool volumeOk = parser->withSnapshotLock(
                [&](const tools3000::service::FileIndexStore& store,
                    uint64_t lastUsn,
                    uint32_t volumeSerial) -> bool {
                    meta.exportedGeneration = parser->getIndexGeneration();
                    meta.exportedUsn = lastUsn;
                    dir.volumeSerial = volumeSerial;
                    dir.lastUsn = lastUsn;

                    // Pass 1: 零分配统计活跃记录数、双轨平坦字符池总长、拼音条数与大文件条数
                    uint32_t recCount = 0;
                    uint32_t pinyinCount = 1u;  // index 0 固定保留为 "无拼音" 哨兵
                    uint32_t largeSizeCount = 0;
                    uint64_t nameAsciiBytes = 1ULL;  // offset 0 保留 '\0'
                    uint64_t nameWideChars = 1ULL;   // offset 0 保留 L'\0'
                    uint64_t pyAsciiBytes = 0ULL;
                    uint64_t pyWideChars = 0ULL;

                    const size_t totalSlots = store.slotCount();
                    for (size_t i = 0; i < totalSlots; ++i) {
                        const auto* rec = store.at(i);
                        if (!rec) continue;
                        if (recCount == (std::numeric_limits<uint32_t>::max)()) return false;
                        ++recCount;

                        std::string_view nA;
                        std::wstring_view nW;
                        store.rawNameView(*rec, nA, nW);
                        if (rec->isAsciiName()) {
                            nameAsciiBytes += nA.size();
                        } else {
                            nameWideChars += nW.size();
                        }

                        std::string_view pA;
                        std::wstring_view pW;
                        bool pyIsAscii = true;
                        if (store.rawPinyinView(*rec, pA, pW, pyIsAscii)) {
                            if (pinyinCount == (std::numeric_limits<uint32_t>::max)()) return false;
                            ++pinyinCount;
                            if (pyIsAscii) {
                                pyAsciiBytes += pA.size();
                            } else {
                                pyWideChars += pW.size();
                            }
                        }

                        if (store.fileSizeOf(*rec) >= StoredFileRecord::kLargeSizeSentinel) {
                            if (largeSizeCount == (std::numeric_limits<uint32_t>::max)()) return false;
                            ++largeSizeCount;
                        }
                    }

                    const uint64_t totalAsciiBytes = nameAsciiBytes + pyAsciiBytes;
                    const uint64_t totalWideChars = nameWideChars + pyWideChars;
                    if (totalAsciiBytes > (std::numeric_limits<uint32_t>::max)() ||
                        totalWideChars > (std::numeric_limits<uint32_t>::max)()) {
                        return false;
                    }

                    const uint32_t hashSlotCount = computeHashSlotCapacityV3(recCount);
                    if (recCount > 0 && hashSlotCount == 0) {
                        return false;
                    }

                    dir.recordCount = recCount;
                    dir.hashSlotCount = hashSlotCount;
                    dir.pinyinCount = pinyinCount;
                    dir.largeSizeCount = largeSizeCount;
                    dir.asciiPoolBytes = totalAsciiBytes;
                    dir.widePoolChars = totalWideChars;

                    // 区段 1: StoredFileRecord[recCount]（同步构建紧凑 FRN 开放寻址哈希表与大文件侧表）
                    if (!alignFileTo8(hFile, fileOffset)) return false;
                    dir.recordsOffset = (recCount > 0) ? fileOffset : 0ULL;

                    std::vector<uint32_t> compactSlots(hashSlotCount, FileIndexStore::kEmptySlot);
                    const uint32_t hashMask = (hashSlotCount > 0) ? (hashSlotCount - 1u) : 0u;
                    std::vector<snapshot_v3::MappedLargeSizeEntry> largeSizes;
                    largeSizes.reserve(largeSizeCount);

                    constexpr size_t kRecChunkCount = 52428u;  // ~2 MiB
                    std::vector<StoredFileRecord> recChunk;
                    recChunk.reserve((std::min<size_t>)(recCount, kRecChunkCount));

                    uint32_t nextNameAsciiOff = 1u;
                    uint32_t nextNameWideOff = 1u;
                    uint32_t nextPinyinSlot = 1u;
                    uint32_t outIndex = 0u;

                    for (size_t i = 0; i < totalSlots; ++i) {
                        const auto* rec = store.at(i);
                        if (!rec) continue;

                        StoredFileRecord outRec = *rec;
                        outRec.clearFlags(StoredFileRecord::FlagDeleted | StoredFileRecord::FlagHasCreationTime);

                        std::string_view nA;
                        std::wstring_view nW;
                        store.rawNameView(*rec, nA, nW);
                        if (outRec.isAsciiName()) {
                            outRec.setNameLength(static_cast<uint16_t>(nA.size()));
                            if (!nA.empty()) {
                                outRec.nameOffset = nextNameAsciiOff;
                                nextNameAsciiOff += static_cast<uint32_t>(nA.size());
                            } else {
                                outRec.nameOffset = 0u;
                            }
                        } else {
                            outRec.setNameLength(static_cast<uint16_t>(nW.size()));
                            if (!nW.empty()) {
                                outRec.nameOffset = nextNameWideOff;
                                nextNameWideOff += static_cast<uint32_t>(nW.size());
                            } else {
                                outRec.nameOffset = 0u;
                            }
                        }

                        std::string_view pA;
                        std::wstring_view pW;
                        bool pyIsAscii = true;
                        if (store.rawPinyinView(*rec, pA, pW, pyIsAscii)) {
                            outRec.pinyinSlot = nextPinyinSlot++;
                        } else {
                            outRec.pinyinSlot = 0u;
                        }

                        const uint64_t fSize = store.fileSizeOf(*rec);
                        if (fSize >= StoredFileRecord::kLargeSizeSentinel) {
                            outRec.fileSize32 = StoredFileRecord::kLargeSizeSentinel;
                            largeSizes.push_back(snapshot_v3::MappedLargeSizeEntry{outRec.frn, fSize});
                        } else {
                            outRec.fileSize32 = static_cast<uint32_t>(fSize);
                        }

                        if (hashSlotCount > 0 && outRec.frn != 0) {
                            uint32_t probe = static_cast<uint32_t>(FileIndexStore::mixKey(outRec.frn)) & hashMask;
                            while (compactSlots[probe] != FileIndexStore::kEmptySlot) {
                                probe = (probe + 1u) & hashMask;
                            }
                            compactSlots[probe] = outIndex;
                        }

                        recChunk.push_back(outRec);
                        ++outIndex;
                        if (recChunk.size() >= kRecChunkCount) {
                            if (!writeChunkWithThrottle(recChunk.data(), recChunk.size() * sizeof(StoredFileRecord))) {
                                return false;
                            }
                            recChunk.clear();
                        }
                    }
                    if (!recChunk.empty()) {
                        if (!writeChunkWithThrottle(recChunk.data(), recChunk.size() * sizeof(StoredFileRecord))) {
                            return false;
                        }
                        recChunk.clear();
                    }
                    recChunk.shrink_to_fit();
                    if (outIndex != recCount ||
                        nextNameAsciiOff != nameAsciiBytes ||
                        nextNameWideOff != nameWideChars ||
                        nextPinyinSlot != pinyinCount) {
                        return false;
                    }

                    // 区段 2: hashSlots[hashSlotCount]
                    if (!alignFileTo8(hFile, fileOffset)) return false;
                    dir.slotsOffset = (hashSlotCount > 0) ? fileOffset : 0ULL;
                    if (!compactSlots.empty()) {
                        constexpr size_t kSlotChunkCount = 1024u * 1024u;  // 4 MiB
                        for (size_t pos = 0; pos < compactSlots.size(); pos += kSlotChunkCount) {
                            const size_t n = (std::min)(kSlotChunkCount, compactSlots.size() - pos);
                            if (!writeChunkWithThrottle(compactSlots.data() + pos, n * sizeof(uint32_t))) {
                                return false;
                            }
                        }
                        compactSlots.clear();
                        compactSlots.shrink_to_fit();
                    }

                    // 区段 3: MappedPinyinEntry[pinyinCount]
                    if (!alignFileTo8(hFile, fileOffset)) return false;
                    dir.pinyinOffset = (pinyinCount > 0) ? fileOffset : 0ULL;
                    {
                        constexpr size_t kPinyinChunkCount = 131072u;  // 1 MiB
                        std::vector<snapshot_v3::MappedPinyinEntry> pyChunk;
                        pyChunk.reserve((std::min<size_t>)(pinyinCount, kPinyinChunkCount));
                        pyChunk.push_back(snapshot_v3::MappedPinyinEntry{});  // index 0 sentinel

                        uint32_t pyAsciiCursor = static_cast<uint32_t>(nameAsciiBytes);
                        uint32_t pyWideCursor = static_cast<uint32_t>(nameWideChars);

                        for (size_t i = 0; i < totalSlots; ++i) {
                            const auto* rec = store.at(i);
                            if (!rec) continue;
                            std::string_view pA;
                            std::wstring_view pW;
                            bool pyIsAscii = true;
                            if (!store.rawPinyinView(*rec, pA, pW, pyIsAscii)) continue;

                            snapshot_v3::MappedPinyinEntry entry{};
                            entry.isAscii = pyIsAscii ? 1u : 0u;
                            if (pyIsAscii) {
                                entry.initialsOffset = pyAsciiCursor;
                                entry.initialsLength = static_cast<uint16_t>(pA.size());
                                pyAsciiCursor += static_cast<uint32_t>(pA.size());
                            } else {
                                entry.initialsOffset = pyWideCursor;
                                entry.initialsLength = static_cast<uint16_t>(pW.size());
                                pyWideCursor += static_cast<uint32_t>(pW.size());
                            }
                            pyChunk.push_back(entry);
                            if (pyChunk.size() >= kPinyinChunkCount) {
                                if (!writeChunkWithThrottle(
                                        pyChunk.data(), pyChunk.size() * sizeof(snapshot_v3::MappedPinyinEntry))) {
                                    return false;
                                }
                                pyChunk.clear();
                            }
                        }
                        if (!pyChunk.empty()) {
                            if (!writeChunkWithThrottle(
                                    pyChunk.data(), pyChunk.size() * sizeof(snapshot_v3::MappedPinyinEntry))) {
                                return false;
                            }
                        }
                        if (pyAsciiCursor != totalAsciiBytes || pyWideCursor != totalWideChars) {
                            return false;
                        }
                    }

                    // 区段 4: MappedLargeSizeEntry[largeSizeCount]（按 frn 严格升序，供 O(log L) 二分查询）
                    if (!alignFileTo8(hFile, fileOffset)) return false;
                    dir.largeSizesOffset = (!largeSizes.empty()) ? fileOffset : 0ULL;
                    if (!largeSizes.empty()) {
                        std::sort(largeSizes.begin(), largeSizes.end(),
                                  [](const snapshot_v3::MappedLargeSizeEntry& a,
                                     const snapshot_v3::MappedLargeSizeEntry& b) noexcept {
                                      return a.frn < b.frn;
                                  });
                        if (!writeChunkWithThrottle(
                                largeSizes.data(), largeSizes.size() * sizeof(snapshot_v3::MappedLargeSizeEntry))) {
                            return false;
                        }
                        largeSizes.clear();
                        largeSizes.shrink_to_fit();
                    }

                    // 区段 5: asciiPool[totalAsciiBytes]（'\0' 哨兵 + 纯 ASCII 文件名 + 纯 ASCII 拼音）
                    if (!alignFileTo8(hFile, fileOffset)) return false;
                    dir.asciiPoolOffset = fileOffset;
                    {
                        constexpr size_t kAsciiChunkBytes = 2u * 1024u * 1024u;  // 2 MiB
                        std::string asciiChunk;
                        asciiChunk.reserve((std::min<size_t>)(static_cast<size_t>(totalAsciiBytes), kAsciiChunkBytes + 2048u));
                        asciiChunk.push_back('\0');
                        uint64_t writtenAscii = 0ULL;

                        auto flushAscii = [&]() -> bool {
                            if (asciiChunk.empty()) return true;
                            if (!writeChunkWithThrottle(asciiChunk.data(), asciiChunk.size())) return false;
                            writtenAscii += asciiChunk.size();
                            asciiChunk.clear();
                            return true;
                        };

                        for (size_t i = 0; i < totalSlots; ++i) {
                            const auto* rec = store.at(i);
                            if (!rec || !rec->isAsciiName()) continue;
                            std::string_view nA;
                            std::wstring_view nW;
                            store.rawNameView(*rec, nA, nW);
                            if (!nA.empty()) {
                                asciiChunk.append(nA.data(), nA.size());
                                if (asciiChunk.size() >= kAsciiChunkBytes && !flushAscii()) return false;
                            }
                        }
                        for (size_t i = 0; i < totalSlots; ++i) {
                            const auto* rec = store.at(i);
                            if (!rec) continue;
                            std::string_view pA;
                            std::wstring_view pW;
                            bool pyIsAscii = true;
                            if (store.rawPinyinView(*rec, pA, pW, pyIsAscii) && pyIsAscii && !pA.empty()) {
                                asciiChunk.append(pA.data(), pA.size());
                                if (asciiChunk.size() >= kAsciiChunkBytes && !flushAscii()) return false;
                            }
                        }
                        if (!flushAscii() || writtenAscii != totalAsciiBytes) return false;
                    }

                    // 区段 6: widePool[totalWideChars]（L'\0' 哨兵 + 非 ASCII 文件名 + 非 ASCII 拼音）
                    if (!alignFileTo8(hFile, fileOffset)) return false;
                    dir.widePoolOffset = fileOffset;
                    {
                        constexpr size_t kWideChunkChars = 1024u * 1024u;  // 2 MiB
                        std::wstring wideChunk;
                        wideChunk.reserve((std::min<size_t>)(static_cast<size_t>(totalWideChars), kWideChunkChars + 1024u));
                        wideChunk.push_back(L'\0');
                        uint64_t writtenWide = 0ULL;

                        auto flushWide = [&]() -> bool {
                            if (wideChunk.empty()) return true;
                            if (!writeChunkWithThrottle(wideChunk.data(), wideChunk.size() * sizeof(wchar_t))) {
                                return false;
                            }
                            writtenWide += wideChunk.size();
                            wideChunk.clear();
                            return true;
                        };

                        for (size_t i = 0; i < totalSlots; ++i) {
                            const auto* rec = store.at(i);
                            if (!rec || rec->isAsciiName()) continue;
                            std::string_view nA;
                            std::wstring_view nW;
                            store.rawNameView(*rec, nA, nW);
                            if (!nW.empty()) {
                                wideChunk.append(nW.data(), nW.size());
                                if (wideChunk.size() >= kWideChunkChars && !flushWide()) return false;
                            }
                        }
                        for (size_t i = 0; i < totalSlots; ++i) {
                            const auto* rec = store.at(i);
                            if (!rec) continue;
                            std::string_view pA;
                            std::wstring_view pW;
                            bool pyIsAscii = true;
                            if (store.rawPinyinView(*rec, pA, pW, pyIsAscii) && !pyIsAscii && !pW.empty()) {
                                wideChunk.append(pW.data(), pW.size());
                                if (wideChunk.size() >= kWideChunkChars && !flushWide()) return false;
                            }
                        }
                        if (!flushWide() || writtenWide != totalWideChars) return false;
                    }

                    if (!alignFileTo8(hFile, fileOffset)) return false;
                    return true;
                });

            if (!volumeOk) {
                const DWORD volErr = GetLastError();
                spdlog::warn("saveSnapshot failed while serializing volume {}: (err={})", meta.driveLetter, volErr);
                return failSave("serialize_volume", volErr);
            }
            volDirs[vIdx] = dir;
            totalRecordsAll += dir.recordCount;
            savedVolumes.push_back(meta);
        }

        // 防归零终极守卫：绝不用 0 记录空壳或失败重建覆写磁盘上已有的健康 Tools3000.db
        const uint64_t currentDbSizeBytes = queryExistingFileSize(dbPath);
        if (tools3000::service::shouldBlockEmptySnapshotOverwrite(
                static_cast<size_t>(totalRecordsAll), currentDbSizeBytes, anyVolumeFailedRebuild)) {
            spdlog::warn(
                "saveSnapshot blocked empty/failed snapshot overwrite (recordsToSave={}, existingDbBytes={}, anyVolumeFailed={}); preserving existing snapshot",
                totalRecordsAll, currentDbSizeBytes, anyVolumeFailedRebuild);
            return failSave("blocked_empty_snapshot_overwrite", ERROR_CANCELLED);
        }

        // 回填完整的 DbHeaderV3（含精确 fileSizeBytes）与卷目录表
        header.totalRecords = totalRecordsAll;
        header.fileSizeBytes = fileOffset;
        LARGE_INTEGER start{};
        if (!SetFilePointerEx(hFile, start, nullptr, FILE_BEGIN) ||
            !writeAll(hFile, &header, sizeof(header)) ||
            !writeAll(hFile, volDirs.data(), volDirs.size() * sizeof(snapshot_v3::DbVolumeDirectoryV3)) ||
            !FlushFileBuffers(hFile)) {
            return failSave("finalize_header_and_flush", GetLastError());
        }
        if (!CloseHandle(hFile)) {
            const DWORD closeErr = GetLastError();
            spdlog::warn("saveSnapshot failed: CloseHandle on temp snapshot failed (err={})", closeErr);
            hFile = INVALID_HANDLE_VALUE;
            DeleteFileW(tmpPath.c_str());
            return false;
        }
        hFile = INVALID_HANDLE_VALUE;

        // Windows 活跃 mmap 无中断 A/B 热替换协议：
        // 1) 若旧 dbPath 当前未被映射，直接 MoveFileExW 原子覆盖；
        // 2) 若因当前进程活跃只读 mmap 占用返回 SHARING_VIOLATION / ACCESS_DENIED：
        //    因旧映射按 FILE_SHARE_READ | FILE_SHARE_DELETE 打开，Windows 允许同卷重命名为 stalePath，
        //    重命名期间旧视图 100% 稳定可读，再把 tmpPath 原子就位为 dbPath！
        std::wstring stalePath;
        if (!MoveFileExW(tmpPath.c_str(), dbPath.c_str(),
                         MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)) {
            const DWORD moveErr = GetLastError();
            if (moveErr == ERROR_SHARING_VIOLATION || moveErr == ERROR_ACCESS_DENIED) {
                stalePath = dbPath + L".old" + uniqueSuffix;
                if (!MoveFileExW(dbPath.c_str(), stalePath.c_str(), MOVEFILE_REPLACE_EXISTING)) {
                    spdlog::warn("saveSnapshot failed: moving active snapshot aside failed (initialMoveErr={}, renameErr={})",
                                 moveErr, GetLastError());
                    DeleteFileW(tmpPath.c_str());
                    return false;
                }
                if (!MoveFileExW(tmpPath.c_str(), dbPath.c_str(),
                                 MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)) {
                    const DWORD promoteErr = GetLastError();
                    spdlog::warn("saveSnapshot failed: promoting temp snapshot after moving stale backup failed (err={}); rolling back",
                                 promoteErr);
                    // 回滚旧文件至原路径，确保磁盘上始终存在完整快照
                    MoveFileExW(stalePath.c_str(), dbPath.c_str(), MOVEFILE_REPLACE_EXISTING);
                    DeleteFileW(tmpPath.c_str());
                    return false;
                }
            } else {
                spdlog::warn("saveSnapshot failed: atomic MoveFileExW to target snapshot failed (err={})", moveErr);
                DeleteFileW(tmpPath.c_str());
                return false;
            }
        }

        // 立刻打开新 EASYDB03 零拷贝只读映射并无缝热切所有卷基线，释放全部旧私有堆与旧映射句柄
        auto newMappedFile = MappedSnapshotFile::openReadOnly(dbPath);
        if (newMappedFile) {
            for (const auto& meta : savedVolumes) {
                MappedVolumeBaseline volView;
                if (!newMappedFile->getVolumeBaselineAt(meta.dirIndex, volView)) {
                    continue;
                }
                bool needsCatchUp = false;
                if (meta.parser->trySwapMappedBaselineAfterSave(
                        std::move(volView), meta.exportedGeneration, meta.exportedUsn, needsCatchUp) &&
                    needsCatchUp) {
                    postSwapCatchUps.emplace_back(meta.parser, meta.exportedUsn);
                }
            }
        } else {
            spdlog::warn("saveSnapshot: snapshot written to disk, but reopening read-only mmap baseline failed");
        }

        // 此时所有已热切卷均已释放对旧 MappedSnapshotFile 的 shared_ptr 引用，直接清理 stalePath 与已合并的旧侧车
        if (!stalePath.empty()) {
            DeleteFileW(stalePath.c_str());
        }
        (void)removeDeltaSidecar(dbPath);
    }

    // 释放 m_ioMutex 后补跑极少量导出窗口期内产生的并发 USN 事件
    for (const auto& [parser, exportedUsn] : postSwapCatchUps) {
        if (parser) {
            parser->catchUpUsnJournal(exportedUsn);
            parser->shrinkIndexCapacity();
        }
    }

    return true;
}

bool DatabaseManager::saveDeltaSidecar(const std::vector<MftParser*>& parsers, uint64_t* outWrittenBytes) {
    if (outWrittenBytes) *outWrittenBytes = 0ULL;

    std::lock_guard<std::mutex> ioLock(m_ioMutex);
    std::wstring dbPath = getDbPath();
    if (dbPath.empty() || parsers.empty()) {
        return false;
    }

    const std::wstring canonicalPath = canonicalizeSnapshotPath(dbPath);
    if (!canonicalPath.empty() && canonicalPath != dbPath) {
        dbPath = canonicalPath;
        std::lock_guard<std::mutex> pathLock(m_pathMutex);
        m_dbPath = canonicalPath;
    }

    const std::wstring deltaPath = delta_v1::resolveDeltaSidecarPath(dbPath);
    if (deltaPath.empty()) return false;
    cleanupOrphanSnapshotTempFiles(deltaPath);

    std::vector<MftParser*> activeParsers;
    activeParsers.reserve(parsers.size());
    for (auto* parser : parsers) {
        if (!parser || parser->isExternalFolderVolume()) continue;
        if (parser->lastEnumerateFailed() || !parser->isInitialScanDone()) {
            continue;
        }
        activeParsers.push_back(parser);
    }
    if (activeParsers.empty() || activeParsers.size() > delta_v1::kMaxDeltaVolumesV1) {
        return false;
    }

    for (auto* parser : activeParsers) {
        parser->flushPendingUsnChanges();
    }

    const size_t lastSlash = deltaPath.find_last_of(L"\\/");
    if (lastSlash != std::wstring::npos) {
        const std::wstring parentDir = deltaPath.substr(0, lastSlash);
        if (!parentDir.empty() && !tools3000::common::ensureDirectorySafeNoReparse(parentDir)) {
            return false;
        }
    }
    if (tools3000::common::pathContainsReparsePoint(deltaPath)) {
        return false;
    }

    uint64_t baselineTimestamp = 0;
    uint64_t baselineFileSizeBytes = 0;
    const size_t volCount = activeParsers.size();
    std::vector<delta_v1::DeltaVolumeEntryV1> volEntries(volCount);
    std::vector<uint8_t> volDataBuf;
    volDataBuf.reserve(64u * 1024u);

    auto appendBytes = [&](const void* src, size_t n) -> bool {
        if (n == 0) return true;
        if (volDataBuf.size() > delta_v1::kMaxDeltaSidecarFileBytesV1 ||
            n > delta_v1::kMaxDeltaSidecarFileBytesV1 - volDataBuf.size()) {
            return false;
        }
        const auto* p = static_cast<const uint8_t*>(src);
        volDataBuf.insert(volDataBuf.end(), p, p + n);
        return true;
    };

    const uint64_t dirEndOffset =
        sizeof(delta_v1::DeltaHeaderV1) + static_cast<uint64_t>(volCount) * sizeof(delta_v1::DeltaVolumeEntryV1);

    for (size_t vIdx = 0; vIdx < volCount; ++vIdx) {
        MftParser* parser = activeParsers[vIdx];
        delta_v1::DeltaVolumeEntryV1 entry{};
        entry.driveLetter = static_cast<uint16_t>(toUpperDriveChar(parser->getDriveLetter()));
        entry.usnJournalId = tools3000::service::getMftParserUsnJournalId(parser);
        entry.dataOffset = dirEndOffset + static_cast<uint64_t>(volDataBuf.size());
        const size_t dataStartSize = volDataBuf.size();

        bool volOk = parser->withSnapshotLock(
            [&](const tools3000::service::FileIndexStore& store,
                uint64_t lastUsn,
                uint32_t volumeSerial) -> bool {
                uint64_t ts = 0;
                uint64_t sz = 0;
                if (!store.baselineIdentity(ts, sz)) {
                    return false;
                }
                if (baselineTimestamp == 0) {
                    baselineTimestamp = ts;
                    baselineFileSizeBytes = sz;
                } else if (baselineTimestamp != ts || baselineFileSizeBytes != sz) {
                    return false;
                }

                entry.volumeSerial = volumeSerial;
                entry.lastUsn = lastUsn;

                std::vector<uint64_t> deletedFrns;
                std::vector<const StoredFileRecord*> liveDeltaRecs;
                liveDeltaRecs.reserve(store.deltaRecordCount());
                store.forEachDeltaChange(
                    [&](const StoredFileRecord& rec) { liveDeltaRecs.push_back(&rec); },
                    [&](uint64_t frn) { deletedFrns.push_back(frn); });

                entry.deletedFrnCount = static_cast<uint32_t>(deletedFrns.size());
                entry.liveRecordCount = static_cast<uint32_t>(liveDeltaRecs.size());

                if (!deletedFrns.empty() &&
                    !appendBytes(deletedFrns.data(), deletedFrns.size() * sizeof(uint64_t))) {
                    return false;
                }

                for (const auto* rec : liveDeltaRecs) {
                    std::string_view nA;
                    std::wstring_view nW;
                    store.rawNameView(*rec, nA, nW);

                    delta_v1::DeltaRecordPodV1 pod{};
                    pod.frn = rec->frn;
                    pod.parentFrn = rec->parentFrn;
                    pod.fileSize = store.fileSizeOf(*rec);
                    pod.creationTime = store.creationTimeOf(*rec);
                    pod.lastWriteTime = store.lastWriteTimeOf(*rec);
                    pod.attributes = rec->unpackAttributes();
                    uint8_t flags = 0;
                    if (rec->isDirectory()) flags |= delta_v1::kDeltaFlagDirectory;
                    if (rec->isAsciiName()) flags |= delta_v1::kDeltaFlagAsciiName;
                    if (rec->isMetadataHydrated()) flags |= delta_v1::kDeltaFlagMetadataHydrated;
                    pod.flags = flags;

                    if (rec->isAsciiName()) {
                        if (nA.size() > delta_v1::kMaxDeltaNameCharsV1) return false;
                        pod.nameCharCount = static_cast<uint16_t>(nA.size());
                        if (!appendBytes(&pod, sizeof(pod))) return false;
                        if (!nA.empty() && !appendBytes(nA.data(), nA.size())) return false;
                    } else {
                        if (nW.size() > delta_v1::kMaxDeltaNameCharsV1) return false;
                        pod.nameCharCount = static_cast<uint16_t>(nW.size());
                        if (!appendBytes(&pod, sizeof(pod))) return false;
                        if (!nW.empty() && !appendBytes(nW.data(), nW.size() * sizeof(wchar_t))) return false;
                    }
                }
                return true;
            });

        if (!volOk) {
            return false;
        }
        entry.dataBytes = static_cast<uint64_t>(volDataBuf.size() - dataStartSize);
        volEntries[vIdx] = entry;
    }

    if (baselineTimestamp == 0 || baselineFileSizeBytes == 0) {
        return false;
    }

    const size_t dirBytes = volEntries.size() * sizeof(delta_v1::DeltaVolumeEntryV1);
    const uint64_t totalPayloadBytes = static_cast<uint64_t>(dirBytes + volDataBuf.size());
    if (sizeof(delta_v1::DeltaHeaderV1) + totalPayloadBytes > delta_v1::kMaxDeltaSidecarFileBytesV1) {
        return false;
    }

    delta_v1::DeltaPayloadHasher hasher;
    hasher.update(volEntries.data(), dirBytes);
    hasher.update(volDataBuf.data(), volDataBuf.size());

    delta_v1::DeltaHeaderV1 header{};
    header.magic = delta_v1::kDeltaMagicV1;
    header.version = delta_v1::kDeltaVersionV1;
    header.volumeCount = static_cast<uint32_t>(volCount);
    header.baselineTimestamp = baselineTimestamp;
    header.baselineFileSizeBytes = baselineFileSizeBytes;
    FILETIME ft{};
    GetSystemTimeAsFileTime(&ft);
    ULARGE_INTEGER uli{};
    uli.LowPart = ft.dwLowDateTime;
    uli.HighPart = ft.dwHighDateTime;
    header.savedTimestamp = uli.QuadPart;
    header.payloadBytes = totalPayloadBytes;
    header.payloadFnv64 = hasher.finishFnv64();
    header.payloadCrc32 = hasher.finishCrc32();

    static std::atomic<uint64_t> s_deltaTmpSeq{0};
    const uint64_t seq = s_deltaTmpSeq.fetch_add(1, std::memory_order_relaxed) + 1;
    const std::wstring tmpPath =
        deltaPath + L"." + std::to_wstring(GetCurrentProcessId()) +
        L"_" + std::to_wstring(GetTickCount64()) + L"_" + std::to_wstring(seq) + L".tmp";
    if (tools3000::common::pathContainsReparsePoint(tmpPath)) {
        return false;
    }

    HANDLE hFile = CreateFileW(
        tmpPath.c_str(),
        GENERIC_WRITE,
        0,
        nullptr,
        CREATE_ALWAYS,
        FILE_ATTRIBUTE_NORMAL | FILE_FLAG_SEQUENTIAL_SCAN | FILE_FLAG_OPEN_REPARSE_POINT,
        nullptr);
    if (hFile == INVALID_HANDLE_VALUE) {
        return false;
    }
    BY_HANDLE_FILE_INFORMATION tmpInfo{};
    if (GetFileType(hFile) != FILE_TYPE_DISK ||
        !GetFileInformationByHandle(hFile, &tmpInfo) ||
        (tmpInfo.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY)) != 0) {
        CloseHandle(hFile);
        DeleteFileW(tmpPath.c_str());
        return false;
    }

    const bool writeOk =
        writeAll(hFile, &header, sizeof(header)) &&
        writeAll(hFile, volEntries.data(), dirBytes) &&
        writeAll(hFile, volDataBuf.data(), volDataBuf.size()) &&
        (FlushFileBuffers(hFile) != FALSE);
    const bool closeOk = (CloseHandle(hFile) != FALSE);
    if (!writeOk || !closeOk) {
        DeleteFileW(tmpPath.c_str());
        return false;
    }

    if (!MoveFileExW(tmpPath.c_str(), deltaPath.c_str(),
                     MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)) {
        DeleteFileW(tmpPath.c_str());
        return false;
    }

    if (outWrittenBytes) {
        *outWrittenBytes = sizeof(delta_v1::DeltaHeaderV1) + totalPayloadBytes;
    }
    return true;
}

bool DatabaseManager::loadSnapshot(std::vector<MftParser*>& parsers,
                                   bool* outNeedsV3Upgrade,
                                   bool* outDeltaSidecarLoaded) {
    if (outNeedsV3Upgrade) {
        *outNeedsV3Upgrade = false;
    }
    if (outDeltaSidecarLoaded) {
        *outDeltaSidecarLoaded = false;
    }
    const std::wstring dbPath = getDbPath();
    if (dbPath.empty() || parsers.empty()) return false;

    cleanupStaleSnapshotFiles(dbPath);
    cleanupOrphanSnapshotTempFiles(dbPath);
    const std::wstring deltaPath = delta_v1::resolveDeltaSidecarPath(dbPath);
    cleanupOrphanSnapshotTempFiles(deltaPath);

    std::vector<std::pair<MftParser*, uint64_t>> pendingCatchUps;
    bool anyVolumeLoaded = false;

    {
        std::lock_guard<std::mutex> ioLock(m_ioMutex);

        // 先快速窥探前 16 字节魔数与版本号（零整文件映射开销）
        DbHeader probeHeader{};
        {
            ScopedHandle hProbe(CreateFileW(
                dbPath.c_str(),
                GENERIC_READ,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                nullptr,
                OPEN_EXISTING,
                0,
                nullptr));
            if (hProbe.handle == INVALID_HANDLE_VALUE) {
                return false;
            }
            DWORD bytesRead = 0;
            if (!ReadFile(hProbe.handle, &probeHeader, sizeof(probeHeader), &bytesRead, nullptr) ||
                bytesRead != sizeof(probeHeader)) {
                return false;
            }
        }

        // ── 路径 A：EASYDB03 零拷贝只读 mmap 毫秒级挂载 ─────────────────────────
        if (probeHeader.magic == snapshot_v3::kDbMagicV3 && probeHeader.version == snapshot_v3::kDbVersionV3) {
            auto mappedFile = MappedSnapshotFile::openReadOnly(dbPath);
            if (!mappedFile) {
                return false;
            }

            pendingCatchUps.reserve(mappedFile->volumeCount());
            for (size_t i = 0; i < mappedFile->volumeCount(); ++i) {
                MappedVolumeBaseline volView;
                if (!mappedFile->getVolumeBaselineAt(i, volView)) {
                    continue;
                }
                const wchar_t drive = toUpperDriveChar(volView.driveLetter);
                MftParser* targetParser = nullptr;
                if (volView.hasVolumeGuid) {
                    for (auto* parser : parsers) {
                        if (parser && !parser->isExternalFolderVolume() &&
                            parser->hasVolumeGuidBytes() &&
                            parser->getVolumeGuidBytes() == volView.volumeGuidBytes) {
                            targetParser = parser;
                            break;
                        }
                    }
                }
                if (!targetParser && drive != L'\0') {
                    for (auto* parser : parsers) {
                        if (parser && !parser->isExternalFolderVolume() &&
                            toUpperDriveChar(parser->getDriveLetter()) == drive) {
                            targetParser = parser;
                            break;
                        }
                    }
                }
                if (!targetParser) continue;

                const uint64_t lastUsn = volView.lastUsn;
                const uint32_t serial = volView.volumeSerial;
                if (targetParser->attachMappedBaseline(std::move(volView), lastUsn, serial)) {
                    pendingCatchUps.emplace_back(targetParser, lastUsn);
                    anyVolumeLoaded = true;
                }
            }

            // 若存在与当前 EASYDB03 基线严格绑定且双校验和通过的 EASYDL01 轻量侧车，毫秒级重放并推进追平游标
            if (anyVolumeLoaded && !deltaPath.empty() && !tools3000::common::pathContainsReparsePoint(deltaPath)) {
                ScopedHandle hDelta(CreateFileW(
                    deltaPath.c_str(),
                    GENERIC_READ,
                    FILE_SHARE_READ | FILE_SHARE_DELETE,
                    nullptr,
                    OPEN_EXISTING,
                    FILE_FLAG_SEQUENTIAL_SCAN | FILE_FLAG_OPEN_REPARSE_POINT,
                    nullptr));
                if (hDelta.handle != INVALID_HANDLE_VALUE) {
                    LARGE_INTEGER deltaSizeLi{};
                    bool deltaValid = false;
                    size_t replayedVolumes = 0;
                    size_t replayedUpserts = 0;
                    size_t replayedDeletes = 0;
                    if (GetFileSizeEx(hDelta.handle, &deltaSizeLi) &&
                        deltaSizeLi.QuadPart >= static_cast<LONGLONG>(sizeof(delta_v1::DeltaHeaderV1)) &&
                        static_cast<uint64_t>(deltaSizeLi.QuadPart) <= delta_v1::kMaxDeltaSidecarFileBytesV1) {
                        const size_t totalDeltaBytes = static_cast<size_t>(deltaSizeLi.QuadPart);
                        std::vector<uint8_t> rawDelta(totalDeltaBytes);
                        size_t readTotal = 0;
                        bool readOk = true;
                        while (readTotal < totalDeltaBytes) {
                            const DWORD chunk = static_cast<DWORD>(
                                (std::min<size_t>)(totalDeltaBytes - readTotal, 16u * 1024u * 1024u));
                            DWORD got = 0;
                            if (!ReadFile(hDelta.handle, rawDelta.data() + readTotal, chunk, &got, nullptr) || got == 0) {
                                readOk = false;
                                break;
                            }
                            readTotal += got;
                        }
                        if (readOk) {
                            delta_v1::DeltaHeaderV1 dHeader{};
                            std::memcpy(&dHeader, rawDelta.data(), sizeof(dHeader));
                            if (delta_v1::validateDeltaHeaderAgainstBaseline(
                                    dHeader,
                                    mappedFile->header().timestamp,
                                    mappedFile->header().fileSizeBytes,
                                    totalDeltaBytes)) {
                                delta_v1::DeltaPayloadHasher verifyHasher;
                                verifyHasher.update(rawDelta.data() + sizeof(delta_v1::DeltaHeaderV1),
                                                    static_cast<size_t>(dHeader.payloadBytes));
                                if (verifyHasher.finishFnv64() == dHeader.payloadFnv64 &&
                                    verifyHasher.finishCrc32() == dHeader.payloadCrc32) {
                                    deltaValid = true;
                                    const size_t dirOffset = sizeof(delta_v1::DeltaHeaderV1);
                                    for (uint32_t v = 0; v < dHeader.volumeCount; ++v) {
                                        delta_v1::DeltaVolumeEntryV1 volEntry{};
                                        std::memcpy(&volEntry,
                                                    rawDelta.data() + dirOffset + static_cast<size_t>(v) * sizeof(volEntry),
                                                    sizeof(volEntry));
                                        if (volEntry.dataOffset < dirOffset + static_cast<size_t>(dHeader.volumeCount) * sizeof(volEntry) ||
                                            volEntry.dataOffset > totalDeltaBytes ||
                                            volEntry.dataBytes > totalDeltaBytes - volEntry.dataOffset) {
                                            deltaValid = false;
                                            break;
                                        }
                                        const wchar_t drive = toUpperDriveW(volEntry.driveLetter);
                                        size_t catchUpIdx = pendingCatchUps.size();
                                        for (size_t k = 0; k < pendingCatchUps.size(); ++k) {
                                            MftParser* cand = pendingCatchUps[k].first;
                                            if (!cand) continue;
                                            if (drive != L'\0') {
                                                if (toUpperDriveChar(cand->getDriveLetter()) == drive) {
                                                    catchUpIdx = k;
                                                    break;
                                                }
                                            } else if (cand->getDriveLetter() == '\0' &&
                                                       volEntry.volumeSerial != 0 &&
                                                       cand->getVolumeSerialNumber() == volEntry.volumeSerial &&
                                                       (volEntry.usnJournalId == 0ULL ||
                                                        tools3000::service::getMftParserUsnJournalId(cand) == volEntry.usnJournalId)) {
                                                catchUpIdx = k;
                                                break;
                                            }
                                        }
                                        if (catchUpIdx >= pendingCatchUps.size()) continue;

                                        const size_t volEnd = static_cast<size_t>(volEntry.dataOffset + volEntry.dataBytes);
                                        size_t cur = static_cast<size_t>(volEntry.dataOffset);
                                        const uint64_t delBytes = static_cast<uint64_t>(volEntry.deletedFrnCount) * sizeof(uint64_t);
                                        if (delBytes > volEnd - cur) {
                                            deltaValid = false;
                                            break;
                                        }
                                        std::vector<uint64_t> deletedFrns(volEntry.deletedFrnCount);
                                        if (delBytes > 0) {
                                            std::memcpy(deletedFrns.data(), rawDelta.data() + cur, static_cast<size_t>(delBytes));
                                            cur += static_cast<size_t>(delBytes);
                                        }

                                        std::vector<FileRecordInit> upserts;
                                        std::vector<bool> hydratedFlags;
                                        upserts.reserve(volEntry.liveRecordCount);
                                        hydratedFlags.reserve(volEntry.liveRecordCount);
                                        bool recsOk = true;
                                        for (uint32_t r = 0; r < volEntry.liveRecordCount; ++r) {
                                            if (sizeof(delta_v1::DeltaRecordPodV1) > volEnd - cur) {
                                                recsOk = false;
                                                break;
                                            }
                                            delta_v1::DeltaRecordPodV1 pod{};
                                            std::memcpy(&pod, rawDelta.data() + cur, sizeof(pod));
                                            cur += sizeof(pod);
                                            if (pod.nameCharCount > delta_v1::kMaxDeltaNameCharsV1) {
                                                recsOk = false;
                                                break;
                                            }
                                            const bool isAscii = (pod.flags & delta_v1::kDeltaFlagAsciiName) != 0;
                                            const size_t nameBytes = isAscii
                                                ? static_cast<size_t>(pod.nameCharCount)
                                                : static_cast<size_t>(pod.nameCharCount) * sizeof(wchar_t);
                                            if (nameBytes > volEnd - cur) {
                                                recsOk = false;
                                                break;
                                            }
                                            FileRecordInit init{};
                                            init.fileReferenceNumber = pod.frn;
                                            init.parentFileReferenceNumber = pod.parentFrn;
                                            init.fileSize = pod.fileSize;
                                            init.creationTime = pod.creationTime;
                                            init.lastWriteTime = pod.lastWriteTime;
                                            init.fileAttributes = pod.attributes;
                                            init.isDirectory = (pod.flags & delta_v1::kDeltaFlagDirectory) != 0;
                                            init.fileName.resize(pod.nameCharCount);
                                            if (pod.nameCharCount > 0) {
                                                if (isAscii) {
                                                    const char* s = reinterpret_cast<const char*>(rawDelta.data() + cur);
                                                    for (uint16_t ci = 0; ci < pod.nameCharCount; ++ci) {
                                                        init.fileName[ci] = static_cast<wchar_t>(static_cast<unsigned char>(s[ci]));
                                                    }
                                                } else {
                                                    std::memcpy(init.fileName.data(), rawDelta.data() + cur, nameBytes);
                                                }
                                                cur += nameBytes;
                                            }
                                            upserts.push_back(std::move(init));
                                            hydratedFlags.push_back((pod.flags & delta_v1::kDeltaFlagMetadataHydrated) != 0);
                                        }
                                        if (!recsOk || cur != volEnd) {
                                            deltaValid = false;
                                            break;
                                        }

                                        MftParser* targetParser = pendingCatchUps[catchUpIdx].first;
                                        if (targetParser->applyDeltaSidecar(
                                                deletedFrns, upserts, hydratedFlags,
                                                volEntry.lastUsn, volEntry.volumeSerial, volEntry.usnJournalId)) {
                                            if (volEntry.lastUsn > pendingCatchUps[catchUpIdx].second) {
                                                pendingCatchUps[catchUpIdx].second = volEntry.lastUsn;
                                            }
                                            ++replayedVolumes;
                                            replayedUpserts += upserts.size();
                                            replayedDeletes += deletedFrns.size();
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if (hDelta.handle != INVALID_HANDLE_VALUE) {
                        CloseHandle(hDelta.handle);
                        hDelta.handle = INVALID_HANDLE_VALUE;
                    }
                    if (deltaValid && replayedVolumes > 0) {
                        if (outDeltaSidecarLoaded) {
                            *outDeltaSidecarLoaded = true;
                        }
                        spdlog::info(
                            "Replayed delta sidecar Tools3000.db.delta ({} KB, volumes={}, upserts={}, deletes={})",
                            static_cast<uint64_t>(deltaSizeLi.QuadPart) / 1024ULL,
                            replayedVolumes, replayedUpserts, replayedDeletes);
                    } else if (!deltaValid) {
                        spdlog::warn("Discarding stale or corrupt delta sidecar Tools3000.db.delta; falling back to baseline USN catch-up");
                        (void)removeDeltaSidecar(dbPath);
                    }
                }
            }
        } else {
            // ── 路径 B：100% 向下兼容旧版 EASYDB02 / EASYDB01 流式读取 ──────────
            const bool validV2 = probeHeader.magic == 0x3230424459534145ULL && probeHeader.version == 2;
            const bool validV1 = probeHeader.magic == 0x3130424459534145ULL && probeHeader.version == 1;
            if (!validV2 && !validV1) {
                return false;
            }

            ScopedHandle hFile(CreateFileW(
                dbPath.c_str(),
                GENERIC_READ,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                nullptr,
                OPEN_EXISTING,
                FILE_FLAG_SEQUENTIAL_SCAN,
                nullptr));
            if (hFile.handle == INVALID_HANDLE_VALUE) {
                return false;
            }

            LARGE_INTEGER fileSize{};
            if (!GetFileSizeEx(hFile.handle, &fileSize) ||
                fileSize.QuadPart < static_cast<LONGLONG>(sizeof(DbHeader))) {
                return false;
            }
            if (static_cast<uint64_t>(fileSize.QuadPart) > (std::numeric_limits<size_t>::max)()) {
                return false;
            }

            ScopedHandle hMapping(CreateFileMappingW(hFile.handle, nullptr, PAGE_READONLY, 0, 0, nullptr));
            if (!hMapping.handle) {
                return false;
            }

            const size_t totalBytes = static_cast<size_t>(fileSize.QuadPart);
            ScopedMappedView mappedView(MapViewOfFile(hMapping.handle, FILE_MAP_READ, 0, 0, totalBytes));
            const auto* pData = static_cast<const uint8_t*>(mappedView.ptr);
            if (!pData) {
                return false;
            }

            DbHeader header{};
            if (!tools3000::service::safeMappedMemcpy(&header, pData, sizeof(header))) {
                return false;
            }

            size_t cursor = sizeof(DbHeader);
            pendingCatchUps.reserve(header.volumeCount);

            for (uint32_t v = 0; v < header.volumeCount; ++v) {
                if (cursor > totalBytes || sizeof(DbVolumeHeader) > totalBytes - cursor) break;
                DbVolumeHeader volume{};
                if (!tools3000::service::safeMappedMemcpy(&volume, pData + cursor, sizeof(volume))) {
                    break;
                }
                cursor += sizeof(DbVolumeHeader);

                const size_t stringPoolBytes = volume.stringPoolBytes;
                if (stringPoolBytes % sizeof(wchar_t) != 0 ||
                    cursor > totalBytes || stringPoolBytes > totalBytes - cursor) {
                    break;
                }
                const size_t afterStrings = cursor + stringPoolBytes;
                const size_t availableForPods = totalBytes - afterStrings;
                if (volume.recordCount > availableForPods / sizeof(DbRecordPod)) break;
                const size_t podsBytes = static_cast<size_t>(volume.recordCount) * sizeof(DbRecordPod);

                const uint8_t* pStringBytes = pData + cursor;
                cursor += stringPoolBytes;

                const auto* pPodBytes = pData + cursor;
                cursor += podsBytes;

                const size_t totalWChars = stringPoolBytes / sizeof(wchar_t);

                const wchar_t drive = toUpperDriveW(volume.driveLetter);
                MftParser* targetParser = nullptr;
                if (drive != L'\0') {
                    for (auto* parser : parsers) {
                        if (parser && toUpperDriveChar(parser->getDriveLetter()) == drive) {
                            targetParser = parser;
                            break;
                        }
                    }
                }
                if (!targetParser) continue;

                uint32_t podCursor = 0;
                bool pageReadFault = false;

                auto produce = [&](FileRecordInit& r) {
                    if (podCursor >= volume.recordCount) return false;
                    DbRecordPod pod{};
                    if (!tools3000::service::safeMappedMemcpy(
                            &pod,
                            pPodBytes + static_cast<size_t>(podCursor++) * sizeof(DbRecordPod),
                            sizeof(pod))) {
                        pageReadFault = true;
                        return false;
                    }
                    if (pod.nameOffset > totalWChars || pod.nameLen > totalWChars - pod.nameOffset) {
                        pageReadFault = true;
                        return false;
                    }
                    r.fileReferenceNumber = pod.frn;
                    r.parentFileReferenceNumber = pod.parentFrn;
                    r.fileAttributes = pod.attributes;
                    r.isDirectory = (pod.isDirectory != 0);
                    r.fileSize = pod.fileSize;
                    r.creationTime = pod.creationTime;
                    r.lastWriteTime = pod.lastWriteTime;

                    r.fileName.resize(pod.nameLen);
                    if (pod.nameLen > 0) {
                        if (!tools3000::service::safeMappedMemcpy(
                                r.fileName.data(),
                                pStringBytes + static_cast<size_t>(pod.nameOffset) * sizeof(wchar_t),
                                static_cast<size_t>(pod.nameLen) * sizeof(wchar_t))) {
                            pageReadFault = true;
                            return false;
                        }
                    }
                    return true;
                };

                if (targetParser->importSnapshot(produce, volume.recordCount, volume.lastUsn, volume.volumeSerial) &&
                    !pageReadFault) {
                    pendingCatchUps.emplace_back(targetParser, volume.lastUsn);
                    anyVolumeLoaded = true;
                }
            }

            if (anyVolumeLoaded && outNeedsV3Upgrade) {
                *outNeedsV3Upgrade = true;
            }
        }
    }

    // 在释放文件映射句柄与 m_ioMutex 之后再执行各卷 USN 增量追赶，避免锁持有跨卷 I/O
    for (const auto& [parser, lastUsn] : pendingCatchUps) {
        if (parser) {
            parser->catchUpUsnJournal(lastUsn);
            parser->shrinkIndexCapacity();
        }
    }

    return anyVolumeLoaded;
}

}  // namespace tools3000::service::db
