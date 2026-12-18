// EverythingSearchBackend.cpp — 以 Everything 索引替代自研 MFT/USN 索引的服务端后端实现
//
// 设计要点：
//   * Everything 只做“候选生成 + 服务端排序分页”，**精确语义一律本地复核**：
//     每个候选都会重建 `FileRecord`（含拼音视图）并跑 `SearchExpression::matches()`，
//     因此大小写、拼音、正则方言、Everything 1.4 缺失的 dc:/da:/attrib: 子句、
//     以及被翻译器丢弃的语法词都不会因为改用 Everything 而走样。
//   * Everything 1.4 没有相关度排序：相关度（以及类型/属性/运行次数）排序时，
//     本模块预取一个有界窗口（默认 2 万行）做本地排序；空查询全盘浏览与
//     名称/路径/大小/时间/扩展名排序则直接用 Everything 的 offset 分页，
//     保留“打开即列出全部 369 万行”的能力。
//   * 变更感知：没有 USN 监听，改用“条目总数轮询”推进代次（每 2 秒至多一次 IPC），
//     总数变化即代表有新建/删除，前端据此重跑当前查询。

#include "EverythingSearchBackend.h"

#include "../AppLauncherCatalog.h"
#include "../PathExclusionMatcher.h"
#include "../PinyinEngine.h"
#include "../ViewportSession.h"
#include "../content/ContentSearchEngine.h"
#include "../db/RunHistoryManager.h"

#include <windows.h>
#include <tlhelp32.h>

#include <spdlog/spdlog.h>

#include <algorithm>
#include <atomic>
#include <cmath>
#include <cwctype>
#include <memory>
#include <mutex>
#include <unordered_map>
#include <unordered_set>

namespace tools3000::service::everything {
namespace {

// ── 调参常量 ────────────────────────────────────────────────────────────────
constexpr size_t kMaxNameCandidateWindow = 20000;   // 文件名检索候选窗口上限
constexpr size_t kNameBatchSize = 2000;             // 单次 IPC 批量
constexpr size_t kMaxViewportLocalWindow = 20000;   // 本地排序视口窗口上限
constexpr size_t kViewportWindowBatch = 2000;        // 本地窗口单批
constexpr size_t kViewportProbeBatch = 128;         // 视口翻页每次多取一些，抵消本地复核过滤
constexpr size_t kContentBatchSize = 5000;          // 全文候选单批
constexpr size_t kMaxContentCandidates = 150000;    // 全文候选硬上限（IPC 吞吐有限，避免拖垮首屏）
// 时间预算：Everything IPC 在大批量下是线性耗时，必须把“候选窗口”变成“时间预算”，
// 否则一次宽泛查询就可能让前端卡住数秒。
constexpr uint64_t kNameSearchBudgetMs = 350;
constexpr uint64_t kViewportWindowBudgetMs = 1500;
constexpr uint64_t kContentBudgetMs = 2500;
constexpr uint32_t kQueryTimeoutMs = 8000;
constexpr uint64_t kTotalsPollIntervalMs = 2000;
constexpr uint32_t kMaxConsecutiveFailures = 3;
constexpr size_t kMaxExtFilterEntries = 48;         // ext: 列表过长时改为本地过滤，避免超长搜索串

// 只请求 Everything 的“内存快字段”：实测 fullPath+size+dateModified 约 10µs/条，
// 而 dateCreated / dateAccessed / attributes 每个都要 ~0.2ms/条（Everything 逐条查盘），
// 因此这三个字段一律改为本地补齐（候选阶段按需 stat，最终行统一水合）。
constexpr uint32_t kFastRequestFlags =
    kReqFullPathAndFileName | kReqSize | kReqDateModified;

struct RecordScratch {
    std::wstring normalizedName;
    std::wstring pinyinInitials;
    std::wstring pinyinFull;
    std::string asciiInitials;
    std::string asciiFull;
};

char driveLetterOfPath(std::wstring_view fullPath) noexcept {
    if (fullPath.size() >= 2 && fullPath[1] == L':' && std::iswalpha(fullPath[0])) {
        return static_cast<char>(std::towupper(fullPath[0]));
    }
    return 0;
}

std::wstring fileNameOfPath(std::wstring_view fullPath) {
    const size_t pos = fullPath.find_last_of(L"\\/");
    if (pos == std::wstring_view::npos) return std::wstring(fullPath);
    return std::wstring(fullPath.substr(pos + 1));
}

/// 表达式是否含需要“创建时间”的子句（Everything 1.4 不索引创建时间，只能本地 stat）。
bool expressionNeedsCreationTime(const SearchExpression& expr) {
    for (const auto& group : expr.getOrGroups()) {
        for (const auto& clause : group.clauses) {
            if (clause.filterType == SearchFilterType::DateCreated) return true;
        }
    }
    return false;
}

/// 候选阶段按需补齐慢字段：`wantAttributes` 只需一次属性查询，`wantCreationTime` 才做完整 stat。
/// 返回 false 表示需要 stat 但文件已不可访问（已删除/无权限）。
bool applyLocalStat(IpcItem& item, bool wantAttributes, bool wantCreationTime) {
    if (!wantAttributes && !wantCreationTime) return true;
    if (wantCreationTime) {
        WIN32_FILE_ATTRIBUTE_DATA data{};
        if (GetFileAttributesExW(item.fullPath.c_str(), GetFileExInfoStandard, &data)) {
            item.attributes = data.dwFileAttributes;
            item.dateCreated = (static_cast<uint64_t>(data.ftCreationTime.dwHighDateTime) << 32) |
                               static_cast<uint64_t>(data.ftCreationTime.dwLowDateTime);
            item.dateAccessed = (static_cast<uint64_t>(data.ftLastAccessTime.dwHighDateTime) << 32) |
                                static_cast<uint64_t>(data.ftLastAccessTime.dwLowDateTime);
            if (item.dateModified == 0) {
                item.dateModified = (static_cast<uint64_t>(data.ftLastWriteTime.dwHighDateTime) << 32) |
                                    static_cast<uint64_t>(data.ftLastWriteTime.dwLowDateTime);
            }
            if (!item.isDirectory && item.fileSize == 0) {
                item.fileSize = (static_cast<uint64_t>(data.nFileSizeHigh) << 32) |
                                static_cast<uint64_t>(data.nFileSizeLow);
            }
            return true;
        }
        return false;
    }
    const DWORD attrs = GetFileAttributesW(item.fullPath.c_str());
    if (attrs != INVALID_FILE_ATTRIBUTES) {
        item.attributes = attrs;
        return true;
    }
    return false;
}

/// 用 Everything 条目重建 FileRecord 并做表达式匹配；命中时返回 rank。
bool verifyItem(const SearchExpression& expr,
                const IpcItem& item,
                RecordScratch& scratch,
                int& outRank) {
    const std::wstring_view name = item.fileName.empty()
        ? std::wstring_view(fileNameOfPath(item.fullPath))
        : std::wstring_view(item.fileName);
    if (name.empty() || item.fullPath.empty()) return false;

    scratch.normalizedName = SearchExpression::normalize(name);
    PinyinEngine::BuildNormalizedPinyin(
        name, scratch.asciiInitials, scratch.asciiFull, scratch.pinyinInitials, scratch.pinyinFull);

    FileRecord record;
    record.fileName = name;
    record.normalizedName = scratch.normalizedName;
    record.pinyinInitials = scratch.pinyinInitials;
    record.pinyinFull = scratch.pinyinFull;
    record.isDirectory = item.isDirectory;
    record.fileAttributes = item.attributes;
    record.fileSize = item.isDirectory ? 0 : item.fileSize;
    record.creationTime = item.dateCreated;
    record.lastWriteTime = item.dateModified;

    const char drive = driveLetterOfPath(item.fullPath);
    if (!expr.matches(record, static_cast<wchar_t>(drive), item.fullPath)) {
        return false;
    }
    outRank = expr.calculateRank(record);
    return true;
}

SearchResult toSearchResult(const IpcItem& item, int rank) {
    SearchResult result;
    result.fileName = item.fileName.empty() ? fileNameOfPath(item.fullPath) : item.fileName;
    result.fullPath = item.fullPath;
    result.isDirectory = item.isDirectory;
    result.fileSize = item.isDirectory ? 0 : item.fileSize;
    result.creationTime = item.dateCreated;
    result.lastWriteTime = item.dateModified;
    result.lastAccessTime = item.dateAccessed;
    result.fileAttributes = item.attributes;
    result.matchRank = rank;
    result.folderPriority = 200;
    result.pathTier = tools3000::service::kPathTierUncomputed;
    return result;
}

bool isExcludedItem(const IpcItem& item,
                    const SearchExcludeOptions& excludeOpts,
                    const PathExclusionMatcher& matcher) {
    if (excludeOpts.excludeHidden && (item.attributes & FILE_ATTRIBUTE_HIDDEN)) return true;
    if (excludeOpts.excludeSystem && (item.attributes & FILE_ATTRIBUTE_SYSTEM)) return true;
    if (matcher.empty()) return false;
    const std::wstring name = item.fileName.empty() ? fileNameOfPath(item.fullPath) : item.fileName;
    if (matcher.matchesSingleSegmentName(name)) return true;
    const std::wstring lowerPath = PathExclusionMatcher::normalizePathForMatch(item.fullPath);
    return matcher.matchesNormalizedFullPath(lowerPath, /*checkSingleSegmentInPath=*/true);
}

std::wstring appendDriveToken(std::wstring search, char drive) {
    if (drive == 0) return search;
    if (!search.empty()) search.push_back(L' ');
    search.push_back(static_cast<wchar_t>(drive));
    search.push_back(L':');
    return search;
}

bool everythingServiceOrProcessPresent() {
    // 先查服务，再查进程：会话 0 的系统服务也能看到全机进程与服务。
    if (SC_HANDLE scm = OpenSCManagerW(nullptr, nullptr, SC_MANAGER_CONNECT)) {
        SC_HANDLE svc = OpenServiceW(scm, L"Everything", SERVICE_QUERY_STATUS);
        if (svc) {
            SERVICE_STATUS status{};
            const bool exists = QueryServiceStatus(svc, &status) != FALSE;
            CloseServiceHandle(svc);
            CloseServiceHandle(scm);
            if (exists) return true;
        } else {
            CloseServiceHandle(scm);
        }
    }

    HANDLE snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
    if (snapshot == INVALID_HANDLE_VALUE) return false;
    PROCESSENTRY32W entry{};
    entry.dwSize = sizeof(entry);
    bool found = false;
    if (Process32FirstW(snapshot, &entry)) {
        do {
            if (_wcsicmp(entry.szExeFile, L"Everything.exe") == 0) {
                found = true;
                break;
            }
        } while (Process32NextW(snapshot, &entry));
    }
    CloseHandle(snapshot);
    return found;
}

uint64_t fileTimeNow() noexcept {
    FILETIME ft{};
    GetSystemTimeAsFileTime(&ft);
    return (static_cast<uint64_t>(ft.dwHighDateTime) << 32) | static_cast<uint64_t>(ft.dwLowDateTime);
}

std::string wideToUtf8(const std::wstring& text) {
    if (text.empty()) return {};
    const int needed = WideCharToMultiByte(
        CP_UTF8, 0, text.data(), static_cast<int>(text.size()), nullptr, 0, nullptr, nullptr);
    if (needed <= 0) return {};
    std::string out(static_cast<size_t>(needed), '\0');
    WideCharToMultiByte(CP_UTF8, 0, text.data(), static_cast<int>(text.size()),
                        out.data(), needed, nullptr, nullptr);
    return out;
}

// ── 视口会话（单活，语义对齐原生 ViewportSessionStore） ─────────────────────
struct EvViewportSession {
    uint64_t sessionId = 0;
    uint64_t generation = 0;
    std::wstring clientSid;
    bool clientIsAdmin = true;
    bool isExternalClient = false;

    SearchExpression expr;
    SearchParseOptions parseOpts;
    SearchExcludeOptions excludeOpts;
    ViewportSortField sortField = ViewportSortField::Relevance;
    bool ascending = true;

    /// 每条查询 = 一个 OR 组 × 一个启用盘符；空表示不限盘符。
    std::vector<std::wstring> searches;
    std::vector<size_t> searchTotals;
    uint32_t searchFlags = 0;
    uint32_t everythingSort = 0;
    bool localWindow = false;
    std::vector<SearchResult> rows;   // 本地窗口（已排序）
    size_t totalMatched = 0;

    uint64_t lastAccessTick = 0;
};

struct BackendState {
    mutable std::mutex mutex;
    bool active = false;
    IpcStatus status;
    uint64_t totalItems = 0;
    uint64_t generation = 0;
    uint64_t lastTotalsPollTick = 0;
    std::atomic<uint32_t> consecutiveFailures{0};
    std::string lastError;

    std::atomic<uint64_t> nextSessionId{1};
    std::shared_ptr<EvViewportSession> session;
};

BackendState& state() {
    static BackendState s;
    return s;
}

struct ScopedQueryFailure {
    bool ok = false;
    ~ScopedQueryFailure() {
        if (ok) {
            state().consecutiveFailures.store(0, std::memory_order_relaxed);
        } else {
            const uint32_t failures =
                state().consecutiveFailures.fetch_add(1, std::memory_order_relaxed) + 1;
            if (failures == kMaxConsecutiveFailures) {
                spdlog::warn(
                    "Everything backend: {} consecutive query failures, treating backend as unavailable",
                    failures);
            }
        }
    }
};

IpcQueryResult runQuery(const IpcQueryRequest& request) {
    ScopedQueryFailure failureGuard;
    IpcQueryResult result = EverythingGateway::instance().query(request);
    failureGuard.ok = result.ok;
    if (!result.ok) {
        state().lastError = "everything query failed, win32=" + std::to_string(result.win32Error);
    }
    return result;
}

}  // namespace

// ─────────────────────────────────────────────────────────────────────────────
// 生命周期与探测
// ─────────────────────────────────────────────────────────────────────────────

EverythingSearchBackend& EverythingSearchBackend::instance() {
    static EverythingSearchBackend s_instance;
    return s_instance;
}

bool EverythingSearchBackend::detect() {
    wchar_t disableBuf[8]{};
    if (GetEnvironmentVariableW(L"TOOLS3000_DISABLE_EVERYTHING", disableBuf, 8) > 0 &&
        disableBuf[0] != L'\0' && disableBuf[0] != L'0') {
        spdlog::info("Everything backend: disabled by TOOLS3000_DISABLE_EVERYTHING, using native MFT/USN index");
        return false;
    }

    if (!everythingServiceOrProcessPresent()) {
        spdlog::info("Everything backend: no Everything service/process on this machine, using native MFT/USN index");
        return false;
    }

    // 只做同会话直连探测：Everything 的 IPC 窗口只存在于用户会话的 GUI 进程里，
    // 会话 0 的 SCM 服务探测不到窗口，会如实回退到自研 MFT/USN 索引
    // （Everything 模式下应由主程序拉起与 Everything 同会话的便携进程）。
    const IpcStatus status = EverythingGateway::instance().probe();

    auto& st = state();
    {
        std::lock_guard<std::mutex> lock(st.mutex);
        st.status = status;
        st.active = status.reachable && status.dbLoaded;
        st.consecutiveFailures.store(0, std::memory_order_relaxed);
        if (!st.active) {
            st.lastError = status.error.empty()
                ? std::string("everything ipc unreachable")
                : wideToUtf8(status.error);
        }
    }

    if (!st.active) {
        spdlog::info("Everything backend: IPC not usable ({}), falling back to native MFT/USN index",
                     st.lastError);
        return false;
    }

    // 预热总数与代次（maxResults=0 只回 20 字节头，totitems 准确）
    {
        IpcQueryRequest probe;
        probe.search.clear();
        probe.maxResults = 0;
        probe.requestFlags = kReqFileName;
        probe.sortType = kSortNameAsc;
        probe.timeoutMs = kQueryTimeoutMs;
        const IpcQueryResult result = EverythingGateway::instance().query(probe);
        if (result.ok) {
            std::lock_guard<std::mutex> lock(st.mutex);
            st.totalItems = result.totalItems;
            st.lastTotalsPollTick = GetTickCount64();
        }
    }

    spdlog::info(
        "Everything backend active: Everything {}.{}.{}.{} (dbLoaded={}, direct=true, totalItems={}); "
        "native MFT/USN indexing is skipped to avoid duplicate indexes",
        status.majorVersion, status.minorVersion, status.revision, status.buildNumber,
        status.dbLoaded ? "true" : "false", st.totalItems);
    return true;
}

bool EverythingSearchBackend::isActive() const noexcept {
    auto& st = state();
    std::lock_guard<std::mutex> lock(st.mutex);
    return st.active;
}

void EverythingSearchBackend::deactivate(const char* reason) {
    auto& st = state();
    {
        std::lock_guard<std::mutex> lock(st.mutex);
        if (!st.active) return;
        st.active = false;
        st.lastError = reason ? reason : "deactivated";
    }
    spdlog::warn("Everything backend deactivated: {}", reason ? reason : "unknown");
}

BackendDiagnostics EverythingSearchBackend::diagnostics() const {
    auto& st = state();
    std::lock_guard<std::mutex> lock(st.mutex);
    BackendDiagnostics diag;
    diag.active = st.active;
    diag.reachable = st.status.reachable;
    diag.dbLoaded = st.status.dbLoaded;
    diag.majorVersion = st.status.majorVersion;
    diag.minorVersion = st.status.minorVersion;
    diag.revision = st.status.revision;
    diag.buildNumber = st.status.buildNumber;
    diag.totalItems = st.totalItems;
    diag.generation = st.generation;
    diag.consecutiveFailures = st.consecutiveFailures.load(std::memory_order_relaxed);
    diag.lastError = st.lastError;
    return diag;
}

uint32_t EverythingSearchBackend::consecutiveFailures() const noexcept {
    return state().consecutiveFailures.load(std::memory_order_relaxed);
}

void EverythingSearchBackend::hydrateResults(std::vector<SearchResult>& rows) {
    for (auto& row : rows) {
        if (row.fullPath.empty()) continue;
        WIN32_FILE_ATTRIBUTE_DATA data{};
        if (!GetFileAttributesExW(row.fullPath.c_str(), GetFileExInfoStandard, &data)) continue;
        row.fileAttributes = data.dwFileAttributes;
        row.creationTime = (static_cast<uint64_t>(data.ftCreationTime.dwHighDateTime) << 32) |
                           static_cast<uint64_t>(data.ftCreationTime.dwLowDateTime);
        row.lastAccessTime = (static_cast<uint64_t>(data.ftLastAccessTime.dwHighDateTime) << 32) |
                             static_cast<uint64_t>(data.ftLastAccessTime.dwLowDateTime);
        row.lastWriteTime = (static_cast<uint64_t>(data.ftLastWriteTime.dwHighDateTime) << 32) |
                            static_cast<uint64_t>(data.ftLastWriteTime.dwLowDateTime);
        if (!row.isDirectory && row.fileSize == 0) {
            row.fileSize = (static_cast<uint64_t>(data.nFileSizeHigh) << 32) |
                           static_cast<uint64_t>(data.nFileSizeLow);
        }
    }
}

uint64_t EverythingSearchBackend::totalIndexedItems() const noexcept {
    auto& st = state();
    std::lock_guard<std::mutex> lock(st.mutex);
    return st.totalItems;
}

uint64_t EverythingSearchBackend::refreshGeneration() {
    auto& st = state();
    const uint64_t nowTick = GetTickCount64();
    {
        std::lock_guard<std::mutex> lock(st.mutex);
        if (!st.active) return st.generation;
        if (st.lastTotalsPollTick != 0 && nowTick - st.lastTotalsPollTick < kTotalsPollIntervalMs) {
            return st.generation;
        }
        st.lastTotalsPollTick = nowTick;
    }

    IpcQueryRequest probe;
    probe.search.clear();
    probe.maxResults = 0;   // 实测：maxResults=0 只回 20 字节头，totitems 准确且最省
    probe.requestFlags = kReqFileName;
    probe.sortType = kSortNameAsc;
    probe.timeoutMs = kQueryTimeoutMs;
    const IpcQueryResult result = EverythingGateway::instance().query(probe);
    if (!result.ok) return st.generation;

    std::lock_guard<std::mutex> lock(st.mutex);
    if (result.totalItems != st.totalItems) {
        st.totalItems = result.totalItems;
        st.generation += 1;
    }
    return st.generation;
}

// ─────────────────────────────────────────────────────────────────────────────
// 文件名检索
// ─────────────────────────────────────────────────────────────────────────────

std::vector<SearchResult> EverythingSearchBackend::searchNames(
    const std::wstring& query,
    const SearchParseOptions& parseOpts,
    const SearchExcludeOptions& excludeOpts,
    const std::vector<char>& drives,
    size_t limit,
    const MftParser::CancellationCheck& isCancelled) {

    std::vector<SearchResult> results;
    const SearchExpression expr = SearchExpression::parse(query, parseOpts);
    const std::vector<TranslatedGroup> groups = translateExpression(expr, parseOpts);
    if (groups.empty()) return results;

    PathExclusionMatcher exclusion;
    exclusion.compile(excludeOpts.patterns);

    const size_t stopAfterVerified = (std::max<size_t>)(limit * 4, 512);
    const size_t window = std::clamp<size_t>(limit * 8, 2000, kMaxNameCandidateWindow);
    const bool wantAttributes = excludeOpts.excludeHidden || excludeOpts.excludeSystem;
    const bool wantCreationTime = expressionNeedsCreationTime(expr);
    const uint64_t startedTick = GetTickCount64();
    bool budgetExhausted = false;

    std::vector<char> driveList = drives;
    if (driveList.empty()) driveList.push_back(0);

    RecordScratch scratch;
    std::unordered_set<std::wstring> seenPaths;
    seenPaths.reserve(4096);

    for (const auto& group : groups) {
        for (const char drive : driveList) {
            const std::wstring search = appendDriveToken(group.search, drive);
            uint32_t offset = 0;
            while (offset < window && results.size() < stopAfterVerified) {
                if (isCancelled && isCancelled()) return results;
                if (GetTickCount64() - startedTick > kNameSearchBudgetMs) {
                    budgetExhausted = true;
                    break;
                }

                IpcQueryRequest request;
                request.search = search;
                request.searchFlags = group.searchFlags;
                request.offset = offset;
                request.maxResults = static_cast<uint32_t>((std::min)(kNameBatchSize, window - offset));
                request.requestFlags = kFastRequestFlags;
                request.sortType = kSortNameAsc;
                request.timeoutMs = kQueryTimeoutMs;

                IpcQueryResult reply = runQuery(request);
                if (!reply.ok) break;

                for (auto& item : reply.items) {
                    applyLocalStat(item, wantAttributes, wantCreationTime);
                    if (isExcludedItem(item, excludeOpts, exclusion)) continue;
                    int rank = 7;
                    if (!verifyItem(expr, item, scratch, rank)) continue;
                    if (!seenPaths.insert(SearchExpression::normalize(item.fullPath)).second) continue;
                    results.push_back(toSearchResult(item, rank));
                    if (results.size() >= stopAfterVerified) break;
                }

                offset += static_cast<uint32_t>(reply.items.size());
                if (reply.items.size() < request.maxResults || offset >= reply.totalItems) break;
            }
            if (results.size() >= stopAfterVerified || budgetExhausted) break;
        }
        if (results.size() >= stopAfterVerified || budgetExhausted) break;
    }

    if (budgetExhausted) {
        spdlog::debug(
            "Everything name search hit {}ms budget (queryLen={}, candidates={}); returning partial window",
            kNameSearchBudgetMs, query.size(), results.size());
    }
    return results;
}

// ─────────────────────────────────────────────────────────────────────────────
// 全文检索候选集
// ─────────────────────────────────────────────────────────────────────────────

std::vector<ContentCandidate> EverythingSearchBackend::collectContentCandidates(
    const SearchExpression& fileFilterExpr,
    const ContentCandidateOptions& options,
    const MftParser::CancellationCheck& isCancelled) {

    std::vector<ContentCandidate> candidates;
    const auto allowedExts =
        tools3000::service::content::ContentSearchEngine::instance().buildAllowedExtensionSnapshot(
            options.formatFilter);
    if (allowedExts.maxExtLength == 0 || allowedExts.extensions.empty()) {
        return candidates;
    }

    std::wstring extToken;
    if (allowedExts.extensions.size() <= kMaxExtFilterEntries) {
        std::vector<std::wstring> sorted(allowedExts.extensions.begin(), allowedExts.extensions.end());
        std::sort(sorted.begin(), sorted.end());
        for (const auto& ext : sorted) {
            if (ext.empty() || isUnsafeEverythingTerm(ext)) continue;
            if (!extToken.empty()) extToken.push_back(L';');
            extToken += ext;
        }
    }

    const std::vector<TranslatedGroup> groups = translateExpression(fileFilterExpr, SearchParseOptions{});
    if (groups.empty()) return candidates;

    PathExclusionMatcher exclusion;
    exclusion.compile(options.excludeOpts.patterns);

    const uint64_t collectNow = fileTimeNow();
    const size_t maxCandidates = (std::min)(
        options.maxCandidates > 0 ? options.maxCandidates : static_cast<size_t>(300000),
        kMaxContentCandidates);
    const uint64_t startedTick = GetTickCount64();

    RecordScratch scratch;
    for (const auto& group : groups) {
        std::wstring search = L"file:";
        if (!extToken.empty()) {
            search += L" ext:";
            search += extToken;
        }
        if (!group.search.empty()) {
            search.push_back(L' ');
            search += group.search;
        }

        uint32_t offset = 0;
        while (offset < maxCandidates && candidates.size() < maxCandidates) {
            if (isCancelled && isCancelled()) return candidates;
            if (GetTickCount64() - startedTick > kContentBudgetMs) {
                spdlog::debug(
                    "Everything content candidates hit {}ms budget at {} candidates; truncating",
                    kContentBudgetMs, candidates.size());
                break;
            }

            IpcQueryRequest request;
            request.search = search;
            request.searchFlags = group.searchFlags;
            request.offset = offset;
            request.maxResults = static_cast<uint32_t>(
                (std::min)(kContentBatchSize, maxCandidates - candidates.size()));
            request.requestFlags = kFastRequestFlags;
            request.sortType = kSortNameAsc;
            request.timeoutMs = kQueryTimeoutMs;

            IpcQueryResult reply = runQuery(request);
            if (!reply.ok) break;

            for (auto& item : reply.items) {
                if (item.isDirectory) continue;
                if (item.fileSize > 100ULL * 1024ULL * 1024ULL) continue;
                // 云占位 / 隐藏 / 系统属性不在这里过滤：Everything 返回属性要 ~0.2ms/条，
                // 逐条 stat 同样昂贵，改为由调用方在真正打开文件前做一次属性查询。

                const std::wstring name = item.fileName.empty() ? fileNameOfPath(item.fullPath) : item.fileName;
                if (name.size() >= 2 && name[0] == L'~' && name[1] == L'$') continue;

                const size_t dotPos = name.rfind(L'.');
                if (dotPos == std::wstring::npos || dotPos + 1 >= name.size()) continue;
                const std::wstring_view extView = std::wstring_view(name).substr(dotPos + 1);
                if (!allowedExts.contains(extView)) continue;

                if (!exclusion.empty()) {
                    if (exclusion.matchesSingleSegmentName(name)) continue;
                    if (!exclusion.hasOnlySingleSegmentPatterns()) {
                        const std::wstring lowerPath =
                            PathExclusionMatcher::normalizePathForMatch(item.fullPath);
                        if (exclusion.matchesNormalizedFullPath(lowerPath, /*checkSingleSegmentInPath=*/false)) {
                            continue;
                        }
                    }
                }

                if (!fileFilterExpr.isEmpty()) {
                    int ignoredRank = 7;
                    if (!verifyItem(fileFilterExpr, item, scratch, ignoredRank)) continue;
                }

                // ── 优先级评分（对齐原生 CollectContentCandidates 的量级，简化目录基线）──
                const std::wstring lowerPath = PathExclusionMatcher::normalizePathForMatch(item.fullPath);
                double basePriority = 200.0;
                const char drive = driveLetterOfPath(item.fullPath);
                if (drive != 0 && drive != 'C') basePriority += 300.0;
                auto underDir = [&](const std::wstring& lowerDir) {
                    return !lowerDir.empty() && lowerPath.starts_with(lowerDir);
                };
                if (underDir(options.desktopDirLower)) basePriority += 900.0;
                else if (underDir(options.documentsDirLower)) basePriority += 800.0;
                else if (underDir(options.downloadsDirLower)) basePriority += 700.0;
                else if (underDir(options.userProfileDirLower)) basePriority += 400.0;
                if (lowerPath.starts_with(L"c:\\windows") || lowerPath.starts_with(L"c:\\program files")) {
                    basePriority -= 400.0;
                }
                for (const auto& [priorityPath, score] : options.dialogPriorities) {
                    if (!priorityPath.empty() && lowerPath.starts_with(priorityPath)) {
                        basePriority = (std::max)(basePriority, score);
                        break;
                    }
                }

                const std::wstring lowerName = SearchExpression::normalize(name);
                const bool heavyFormat = tools3000::service::content::isHeavyContentExtension(extView);
                double extOffset = 0.0;
                if (lowerName.ends_with(L".min.js") || lowerName.ends_with(L".min.css") ||
                    lowerName.ends_with(L".bundle.js") || lowerName.ends_with(L".chunk.js") ||
                    lowerName.ends_with(L".js.map")) {
                    extOffset -= 2200.0;
                }
                if (item.fileSize > 0 && item.fileSize <= 2ULL * 1024ULL * 1024ULL) {
                    extOffset += 160.0;
                } else if (heavyFormat && item.fileSize > 4ULL * 1024ULL * 1024ULL) {
                    extOffset -= 480.0;
                } else if (item.fileSize > 25ULL * 1024ULL * 1024ULL) {
                    extOffset -= 260.0;
                }

                double recencyBoost = 0.0;
                if (item.dateModified > 0 && collectNow > item.dateModified) {
                    const uint64_t ageDays = (collectNow - item.dateModified) / 864000000000ULL;
                    if (ageDays <= 7ULL) recencyBoost = 450.0;
                    else if (ageDays <= 30ULL) recencyBoost = 240.0;
                    else if (ageDays <= 180ULL) recencyBoost = 100.0;
                }

                ContentCandidate cand;
                cand.fileName = name;
                cand.fullPath = item.fullPath;
                cand.fileSize = item.fileSize;
                cand.creationTime = item.dateCreated;
                cand.lastWriteTime = item.dateModified;
                cand.priorityScore = (std::max)(1.0, basePriority + extOffset + recencyBoost);
                cand.isHeavyFormat = heavyFormat;
                cand.isRotationalDisk = (drive != 0) ? MftParser::isDriveRotationalDisk(drive) : false;
                cand.driveLetter = drive;
                cand.physicalDiskNumber = 0;
                cand.hasPhysicalDiskNumber = false;
                candidates.push_back(std::move(cand));

                if (candidates.size() >= maxCandidates) break;
            }

            offset += static_cast<uint32_t>(reply.items.size());
            if (reply.items.size() < request.maxResults || offset >= reply.totalItems) break;
        }
    }

    return candidates;
}

// ─────────────────────────────────────────────────────────────────────────────
// 视口会话
// ─────────────────────────────────────────────────────────────────────────────

namespace {

void sortRowsLocally(std::vector<SearchResult>& rows, ViewportSortField sortField, bool ascending) {
    if (rows.size() <= 1) return;
    const auto runSnap = tools3000::service::db::RunHistoryManager::instance().captureSnapshot();

    if (sortField == ViewportSortField::Relevance) {
        tools3000::service::launcher::sortLauncherAwareResults(rows, runSnap);
        return;
    }

    const auto nameLess = [](const SearchResult& a, const SearchResult& b) {
        const int cmp = _wcsicmp(a.fileName.c_str(), b.fileName.c_str());
        if (cmp != 0) return cmp < 0;
        return a.fileName < b.fileName;
    };
    const auto extensionOf = [](const SearchResult& r) {
        const size_t dot = r.fileName.rfind(L'.');
        if (r.isDirectory || dot == std::wstring::npos || dot + 1 >= r.fileName.size()) return std::wstring{};
        return SearchExpression::normalize(std::wstring_view(r.fileName).substr(dot + 1));
    };

    std::stable_sort(rows.begin(), rows.end(), [&](const SearchResult& a, const SearchResult& b) {
        switch (sortField) {
            case ViewportSortField::Type: {
                // 类型 = 文件夹优先，再按扩展名（与原生“类型”列的近似语义）
                const bool aDir = a.isDirectory;
                const bool bDir = b.isDirectory;
                if (aDir != bDir) return aDir;
                const std::wstring ea = extensionOf(a);
                const std::wstring eb = extensionOf(b);
                if (ea != eb) return ascending ? (ea < eb) : (eb < ea);
                return nameLess(a, b);
            }
            case ViewportSortField::Attributes: {
                if (a.fileAttributes != b.fileAttributes) {
                    return ascending ? (a.fileAttributes < b.fileAttributes) : (a.fileAttributes > b.fileAttributes);
                }
                return nameLess(a, b);
            }
            case ViewportSortField::RunCount: {
                const auto ha = runSnap.empty() ? tools3000::service::db::RunEntryStats{} : runSnap.lookup(a.fullPath);
                const auto hb = runSnap.empty() ? tools3000::service::db::RunEntryStats{} : runSnap.lookup(b.fullPath);
                if (ha.runCount != hb.runCount) {
                    return ascending ? (ha.runCount < hb.runCount) : (ha.runCount > hb.runCount);
                }
                if (ha.frecencyScore != hb.frecencyScore) return ha.frecencyScore > hb.frecencyScore;
                return nameLess(a, b);
            }
            default:
                return nameLess(a, b);
        }
    });
}

}  // namespace

ViewportOpenOutcome EverythingSearchBackend::openViewport(const ViewportOpenRequest& request) {
    ViewportOpenOutcome outcome;
    auto& st = state();

    auto session = std::make_shared<EvViewportSession>();
    session->sessionId = st.nextSessionId.fetch_add(1, std::memory_order_relaxed);
    session->generation = refreshGeneration();
    session->clientSid = request.clientSid;
    session->clientIsAdmin = request.clientIsAdmin;
    session->isExternalClient = request.isExternalClient;
    session->parseOpts = request.parseOpts;
    session->excludeOpts = request.excludeOpts;
    session->sortField = request.sortField;
    session->ascending = request.ascending;
    session->expr = SearchExpression::parse(request.query, request.parseOpts);
    session->lastAccessTick = GetTickCount64();

    const std::vector<TranslatedGroup> groups = translateExpression(session->expr, request.parseOpts);
    std::vector<char> driveList = request.drives;
    if (driveList.empty()) driveList.push_back(0);

    session->searchFlags = groups.empty() ? 0u : groups.front().searchFlags;
    for (const auto& group : groups) {
        for (const char drive : driveList) {
            session->searches.push_back(appendDriveToken(group.search, drive));
        }
    }

    const bool isEmptyBrowse = request.query.empty() && session->expr.isEmpty();
    uint32_t everythingSort = translateSortType(request.sortField, request.ascending);
    if (everythingSort == 0 && isEmptyBrowse && request.sortField == ViewportSortField::Relevance) {
        // 空查询默认浏览：Everything 可直接按名称分页全盘 369 万行，无需本地窗口。
        everythingSort = kSortNameAsc;
    }

    // 探测每条查询的总数（maxResults=1 的廉价 IPC）
    size_t totalMatched = 0;
    for (const auto& search : session->searches) {
        if (request.isCancelled && request.isCancelled()) {
            outcome.cancelled = true;
            return outcome;
        }
        IpcQueryRequest probe;
        probe.search = search;
        probe.searchFlags = session->searchFlags;
        probe.maxResults = 0;   // 实测：maxResults=0 只回 20 字节 LIST2 头，totitems 准确
        probe.requestFlags = kReqFileName;
        probe.sortType = everythingSort != 0 ? everythingSort : kSortNameAsc;
        probe.timeoutMs = kQueryTimeoutMs;
        const IpcQueryResult reply = runQuery(probe);
        const size_t total = reply.ok ? static_cast<size_t>(reply.totalItems) : 0;
        session->searchTotals.push_back(total);
        totalMatched += total;
    }
    session->totalMatched = totalMatched;

    if (everythingSort != 0) {
        session->everythingSort = everythingSort;
        session->localWindow = false;
        outcome.sessionMode = "everything_paged";
    } else {
        // Everything 无法服务端排序（相关度/类型/属性/运行次数）：预取有界窗口后本地排序。
        session->localWindow = true;
        outcome.sessionMode = "everything_local_window";

        PathExclusionMatcher exclusion;
        exclusion.compile(request.excludeOpts.patterns);
        RecordScratch scratch;
        std::unordered_set<std::wstring> seenPaths;
        const size_t window = (std::min)(totalMatched, kMaxViewportLocalWindow);
        const bool wantAttributes = request.excludeOpts.excludeHidden || request.excludeOpts.excludeSystem;
        const bool wantCreationTime = expressionNeedsCreationTime(session->expr);
        const uint64_t startedTick = GetTickCount64();
        size_t collected = 0;
        for (const auto& search : session->searches) {
            uint32_t offset = 0;
            while (collected < window) {
                if (request.isCancelled && request.isCancelled()) {
                    outcome.cancelled = true;
                    return outcome;
                }
                if (GetTickCount64() - startedTick > kViewportWindowBudgetMs) break;
                IpcQueryRequest fetch;
                fetch.search = search;
                fetch.searchFlags = session->searchFlags;
                fetch.offset = offset;
                fetch.maxResults = static_cast<uint32_t>(
                    (std::min)(kViewportWindowBatch, window - collected));
                fetch.requestFlags = kFastRequestFlags;
                fetch.sortType = kSortNameAsc;
                fetch.timeoutMs = kQueryTimeoutMs;
                IpcQueryResult reply = runQuery(fetch);
                if (!reply.ok) break;
                for (auto& item : reply.items) {
                    applyLocalStat(item, wantAttributes, wantCreationTime);
                    if (isExcludedItem(item, request.excludeOpts, exclusion)) continue;
                    int rank = 7;
                    if (!verifyItem(session->expr, item, scratch, rank)) continue;
                    if (!seenPaths.insert(SearchExpression::normalize(item.fullPath)).second) continue;
                    session->rows.push_back(toSearchResult(item, rank));
                    if (++collected >= window) break;
                }
                offset += static_cast<uint32_t>(reply.items.size());
                if (reply.items.size() < fetch.maxResults || offset >= reply.totalItems) break;
            }
        }
        sortRowsLocally(session->rows, request.sortField, request.ascending);
        session->totalMatched = session->rows.size();
        totalMatched = session->rows.size();
    }

    {
        std::lock_guard<std::mutex> lock(st.mutex);
        st.session = session;
    }

    outcome.ok = true;
    outcome.sessionId = session->sessionId;
    outcome.totalMatched = session->totalMatched;
    outcome.totalIndexedFiles = totalIndexedItems();
    outcome.generation = session->generation;

    const size_t pageSize = std::clamp<size_t>(
        request.pageSize,
        tools3000::service::viewport::kMinPageSize,
        tools3000::service::viewport::kMaxPageSize);
    const ViewportPageOutcome page =
        fetchViewportPage(session->sessionId, 0, pageSize, request.clientSid, request.auth);
    outcome.firstPage = page.items;
    return outcome;
}

ViewportPageOutcome EverythingSearchBackend::fetchViewportPage(
    uint64_t sessionId,
    size_t offset,
    size_t limit,
    std::wstring_view clientSid,
    const tools3000::service::pipe_auth::PipeClientAuthSession* auth) {

    ViewportPageOutcome outcome;
    outcome.sessionId = sessionId;
    outcome.offset = offset;

    auto& st = state();
    std::shared_ptr<EvViewportSession> session;
    {
        std::lock_guard<std::mutex> lock(st.mutex);
        if (!st.session || st.session->sessionId != sessionId) {
            outcome.found = false;
            outcome.stale = true;
            return outcome;
        }
        if (!clientSid.empty() && !st.session->clientSid.empty() &&
            !tools3000::service::pipe_auth::equalsSidIgnoreCase(st.session->clientSid, clientSid)) {
            outcome.found = false;
            outcome.stale = true;
            return outcome;
        }
        session = st.session;
    }

    outcome.found = true;
    outcome.stale = false;
    outcome.totalMatched = session->totalMatched;
    session->lastAccessTick = GetTickCount64();

    const size_t clampedLimit = std::clamp<size_t>(limit, 1, tools3000::service::viewport::kMaxPageSize);
    if (offset >= session->totalMatched) return outcome;

    if (session->localWindow) {
        const size_t end = (std::min)(offset + clampedLimit, session->rows.size());
        outcome.items.reserve(end - offset);
        for (size_t i = offset; i < end; ++i) {
            if (auth != nullptr && !auth->isAdmin &&
                !tools3000::service::pipe_auth::isPathAllowedForClient(session->rows[i].fullPath, *auth)) {
                continue;
            }
            outcome.items.push_back(session->rows[i]);
        }
        hydrateResults(outcome.items);
        return outcome;
    }

    // Everything 服务端分页：定位覆盖 [offset, offset+limit) 的查询段。
    PathExclusionMatcher exclusion;
    exclusion.compile(session->excludeOpts.patterns);
    RecordScratch scratch;
    const bool wantAttributes =
        session->excludeOpts.excludeHidden || session->excludeOpts.excludeSystem;
    const bool wantCreationTime = expressionNeedsCreationTime(session->expr);

    size_t remainingOffset = offset;
    size_t stillNeed = (std::min)(clampedLimit, session->totalMatched - offset);
    for (size_t si = 0; si < session->searches.size() && stillNeed > 0; ++si) {
        const size_t searchTotal = si < session->searchTotals.size() ? session->searchTotals[si] : 0;
        if (remainingOffset >= searchTotal) {
            remainingOffset -= searchTotal;
            continue;
        }

        const size_t localOffset = remainingOffset;
        size_t fetched = 0;
        // 多取一些以抵消本地复核（排除规则 / 语法差异）过滤掉的行。
        const size_t want = (std::min)(searchTotal - localOffset, stillNeed + kViewportProbeBatch);
        IpcQueryRequest request;
        request.search = session->searches[si];
        request.searchFlags = session->searchFlags;
        request.offset = static_cast<uint32_t>(localOffset);
        request.maxResults = static_cast<uint32_t>(want);
        request.requestFlags = kFastRequestFlags;
        request.sortType = session->everythingSort;
        request.timeoutMs = kQueryTimeoutMs;
        IpcQueryResult reply = runQuery(request);
        if (!reply.ok) break;

        for (auto& item : reply.items) {
            if (outcome.items.size() >= clampedLimit) break;
            applyLocalStat(item, wantAttributes, wantCreationTime);
            if (isExcludedItem(item, session->excludeOpts, exclusion)) continue;
            int rank = 7;
            if (!verifyItem(session->expr, item, scratch, rank)) continue;
            if (auth != nullptr && !auth->isAdmin &&
                !tools3000::service::pipe_auth::isPathAllowedForClient(item.fullPath, *auth)) {
                continue;
            }
            outcome.items.push_back(toSearchResult(item, rank));
        }
        fetched = reply.items.size();
        stillNeed = clampedLimit > outcome.items.size() ? clampedLimit - outcome.items.size() : 0;
        remainingOffset = 0;
        if (fetched == 0) continue;
    }

    hydrateResults(outcome.items);
    return outcome;
}

bool EverythingSearchBackend::closeViewport(uint64_t sessionId, std::wstring_view clientSid) {
    auto& st = state();
    std::shared_ptr<EvViewportSession> released;
    {
        std::lock_guard<std::mutex> lock(st.mutex);
        if (!st.session) return true;
        if (sessionId != 0 && st.session->sessionId != sessionId) return false;
        if (!clientSid.empty() && !st.session->clientSid.empty() &&
            !tools3000::service::pipe_auth::equalsSidIgnoreCase(st.session->clientSid, clientSid)) {
            return false;
        }
        released = std::move(st.session);
        st.session.reset();
    }
    released.reset();
    return true;
}

void EverythingSearchBackend::clearViewportSessions() {
    auto& st = state();
    std::shared_ptr<EvViewportSession> released;
    {
        std::lock_guard<std::mutex> lock(st.mutex);
        released = std::move(st.session);
        st.session.reset();
    }
    released.reset();
}

}  // namespace tools3000::service::everything
