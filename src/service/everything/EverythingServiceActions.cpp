// EverythingServiceActions.cpp — 搜索服务接入 Everything 后端的门面实现

#include "EverythingServiceActions.h"

#include "EverythingSearchBackend.h"

#include "../ExternalApiPolicy.h"
#include "../SearchCancellation.h"
#include "../SearchRequestLimits.h"
#include "../ViewportSession.h"
#include "../content/IContentExtractor.h"
#include "../db/RunHistoryManager.h"
#include "../db/SearchHistoryManager.h"

#include <windows.h>
#include <psapi.h>
#include <userenv.h>

#include <algorithm>
#include <chrono>
#include <cwctype>
#include <mutex>

namespace tools3000::service::everything {
namespace {

constexpr uint32_t kMaxConsecutiveFailures = 3;

struct RememberedMemoryPolicy {
    std::mutex mutex;
    std::string mode = "idle_trim";
    uint32_t idleTrimMinutes = 2;
    uint32_t idleStopMinutes = 30;
};

RememberedMemoryPolicy& memoryPolicy() {
    static RememberedMemoryPolicy policy;
    return policy;
}

std::mutex& shutdownMutex() {
    static std::mutex mutex;
    return mutex;
}

std::function<void()>& shutdownHandler() {
    static std::function<void()> handler;
    return handler;
}

void triggerShutdown() {
    std::function<void()> handler;
    {
        std::lock_guard<std::mutex> lock(shutdownMutex());
        handler = shutdownHandler();
    }
    if (handler) handler();
}

std::string toUtf8(const std::wstring& text) {
    if (text.empty()) return {};
    const int needed = WideCharToMultiByte(
        CP_UTF8, 0, text.data(), static_cast<int>(text.size()), nullptr, 0, nullptr, nullptr);
    if (needed <= 0) return {};
    std::string out(static_cast<size_t>(needed), '\0');
    WideCharToMultiByte(CP_UTF8, 0, text.data(), static_cast<int>(text.size()),
                        out.data(), needed, nullptr, nullptr);
    return out;
}

std::wstring fromUtf8(const std::string& text) {
    if (text.empty()) return {};
    const int needed = MultiByteToWideChar(
        CP_UTF8, 0, text.data(), static_cast<int>(text.size()), nullptr, 0);
    if (needed <= 0) return {};
    std::wstring out(static_cast<size_t>(needed), L'\0');
    MultiByteToWideChar(CP_UTF8, 0, text.data(), static_cast<int>(text.size()), out.data(), needed);
    return out;
}

/// 按客户端身份展开 `%VAR%`（优先客户端令牌，失败回退当前进程环境）。
std::wstring expandEnvForClient(const std::wstring& raw, HANDLE clientToken, bool isSameUserProcessSid) {
    if (raw.find(L'%') == std::wstring::npos) return raw;
    std::wstring buffer(32768, L'\0');
    DWORD written = 0;
    if (clientToken != nullptr && !isSameUserProcessSid) {
        written = ExpandEnvironmentStringsForUserW(
            clientToken, raw.c_str(), buffer.data(), static_cast<DWORD>(buffer.size()));
    }
    if (written == 0) {
        written = ExpandEnvironmentStringsW(raw.c_str(), buffer.data(), static_cast<DWORD>(buffer.size()));
    }
    if (written == 0 || written > buffer.size()) return raw;
    buffer.resize(written - 1);
    return buffer;
}

std::wstring normalizeCandidatePathKey(const std::wstring& path) {
    std::wstring key;
    key.reserve(path.size());
    for (const wchar_t ch : path) {
        key.push_back(ch == L'/' ? L'\\' : static_cast<wchar_t>(std::towlower(ch)));
    }
    return key;
}

void querySelfMemoryUsage(uint64_t& outWorkingSetBytes, uint64_t& outPrivateBytes) {
    PROCESS_MEMORY_COUNTERS_EX counters{};
    counters.cb = sizeof(counters);
    outWorkingSetBytes = 0;
    outPrivateBytes = 0;
    if (K32GetProcessMemoryInfo(GetCurrentProcess(),
                                reinterpret_cast<PROCESS_MEMORY_COUNTERS*>(&counters),
                                sizeof(counters))) {
        outWorkingSetBytes = counters.WorkingSetSize;
        outPrivateBytes = counters.PrivateUsage;
    }
}

const char* serviceRunMode() {
    return tools3000::service::pipe_auth::isCurrentProcessLocalSystem() ? "scm_system" : "portable_process";
}

std::string everythingVersionString(const BackendDiagnostics& diag) {
    return std::to_string(diag.majorVersion) + "." + std::to_string(diag.minorVersion) + "." +
           std::to_string(diag.revision) + "." + std::to_string(diag.buildNumber);
}

nlohmann::json makeResultJson(const SearchResult& r,
                              const tools3000::service::db::RunHistorySnapshot& historySnap,
                              bool isExternalClient) {
    if (isExternalClient &&
        tools3000::service::external_api::isSensitiveCredentialPath(r.fullPath)) {
        return nlohmann::json();
    }
    const auto histStats = historySnap.lookup(r.fullPath);
    return {
        {"name", toUtf8(r.fileName)},
        {"path", toUtf8(r.fullPath)},
        {"isDirectory", r.isDirectory},
        {"size", r.fileSize},
        {"creationTime", r.creationTime},
        {"lastWriteTime", r.lastWriteTime},
        {"lastAccessTime", r.lastAccessTime},
        {"attributes", r.fileAttributes},
        {"matchRank", r.matchRank},
        {"runCount", histStats.runCount},
        {"frecencyScore", histStats.frecencyScore}
    };
}

nlohmann::json makeResultsArray(const std::vector<SearchResult>& rows, bool isExternalClient) {
    const auto historySnap = tools3000::service::db::RunHistoryManager::instance().captureSnapshot();
    nlohmann::json arr = nlohmann::json::array();
    for (const auto& row : rows) {
        nlohmann::json item = makeResultJson(row, historySnap, isExternalClient);
        if (!item.is_null()) arr.push_back(std::move(item));
    }
    return arr;
}

std::vector<char> parseDrives(const nlohmann::json& reqJson) {
    std::vector<char> drives;
    if (!reqJson.contains("drives") || !reqJson["drives"].is_array()) return drives;
    for (const auto& d : reqJson["drives"]) {
        if (!d.is_string()) continue;
        const std::string s = d.get<std::string>();
        if (s.empty() || !std::isalpha(static_cast<unsigned char>(s[0]))) continue;
        drives.push_back(static_cast<char>(std::toupper(static_cast<unsigned char>(s[0]))));
    }
    return drives;
}

SearchExcludeOptions parseExcludeOptions(const nlohmann::json& reqJson, HANDLE clientToken, bool sameUser) {
    SearchExcludeOptions opts;
    if (reqJson.contains("excludes") && reqJson["excludes"].is_array()) {
        for (const auto& ex : reqJson["excludes"]) {
            if (!ex.is_string()) continue;
            const std::string s = ex.get<std::string>();
            if (s.empty() || s.size() > tools3000::service::search_limits::MaxExcludeUtf8Bytes) continue;
            if (opts.patterns.size() >= tools3000::service::search_limits::MaxExcludeItems) break;
            opts.patterns.push_back(expandEnvForClient(fromUtf8(s), clientToken, sameUser));
        }
    }
    opts.excludeHidden = reqJson.value("excludeHidden", false);
    opts.excludeSystem = reqJson.value("excludeSystem", false);
    return opts;
}

SearchParseOptions parseSearchOptions(const nlohmann::json& reqJson) {
    SearchParseOptions opts;
    if (reqJson.contains("pinyinEnabled") && reqJson["pinyinEnabled"].is_boolean()) {
        opts.pinyinEnabled = reqJson["pinyinEnabled"].get<bool>();
    } else {
        opts.pinyinEnabled = (PRIMARYLANGID(GetUserDefaultUILanguage()) == LANG_CHINESE);
    }
    opts.matchPath = reqJson.value("matchPath", false);
    opts.caseSensitive = reqJson.value("caseSensitive", false);
    return opts;
}

nlohmann::json handleOpenViewport(const nlohmann::json& reqJson,
                                  const tools3000::service::pipe_auth::PipeClientAuthSession& authSession,
                                  const std::wstring& effectiveClientSid,
                                  bool isExternalClient,
                                  HANDLE clientToken,
                                  bool isSameUserProcessSid) {
    const auto vpT0 = std::chrono::steady_clock::now();

    std::wstring query;
    if (reqJson.contains("query")) {
        if (!reqJson["query"].is_string()) {
            return {{"success", false}, {"results", nlohmann::json::array()}, {"error", "query must be a string"}};
        }
        const std::string& qUtf8 = reqJson["query"].get_ref<const std::string&>();
        if (qUtf8.size() > tools3000::service::search_limits::MaxQueryUtf8Bytes) {
            return {{"success", false}, {"results", nlohmann::json::array()}, {"error", "query exceeds 1024-byte limit"}};
        }
        if (!qUtf8.empty()) {
            query = expandEnvForClient(fromUtf8(qUtf8), clientToken, isSameUserProcessSid);
        }
    }

    uint64_t vpQueryId = 0;
    if (const auto qidIt = reqJson.find("queryId"); qidIt != reqJson.end() && !qidIt->is_null()) {
        if (qidIt->is_number_unsigned()) vpQueryId = qidIt->get<uint64_t>();
        else if (qidIt->is_number_integer() && qidIt->get<int64_t>() > 0) {
            vpQueryId = static_cast<uint64_t>(qidIt->get<int64_t>());
        }
    }

    auto& epochTracker = tools3000::service::query::sharedEpochTracker();
    const uint64_t serverEpoch = epochTracker.issueServerEpoch(vpQueryId);
    const auto isCancelled = [&epochTracker, serverEpoch]() noexcept {
        return epochTracker.isServerEpochStale(serverEpoch);
    };

    ViewportOpenRequest request;
    request.query = std::move(query);
    request.parseOpts = parseSearchOptions(reqJson);
    request.excludeOpts = parseExcludeOptions(reqJson, clientToken, isSameUserProcessSid);
    request.drives = parseDrives(reqJson);
    request.sortField = tools3000::service::viewport::parseSortField(
        reqJson.value("sortField", std::string("relevance")));
    request.ascending = (reqJson.value("sortDirection", std::string("asc")) != "desc");
    request.pageSize = std::clamp<size_t>(
        static_cast<size_t>(reqJson.value("pageSize", static_cast<uint64_t>(tools3000::service::viewport::kDefaultPageSize))),
        tools3000::service::viewport::kMinPageSize,
        tools3000::service::viewport::kMaxPageSize);
    request.clientSid = effectiveClientSid;
    request.clientIsAdmin = authSession.isAdmin;
    request.isExternalClient = isExternalClient;
    request.auth = &authSession;
    request.isCancelled = isCancelled;

    const ViewportOpenOutcome outcome = EverythingSearchBackend::instance().openViewport(request);
    const auto elapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now() - vpT0).count();

    if (!outcome.ok) {
        return {
            {"success", false},
            {"cancelled", outcome.cancelled},
            {"results", nlohmann::json::array()},
            {"elapsedMs", elapsedMs}
        };
    }

    return {
        {"success", true},
        {"available", true},
        {"status", "ready"},
        {"sessionId", outcome.sessionId},
        {"sessionMode", outcome.sessionMode},
        {"totalMatched", outcome.totalMatched},
        {"totalIndexedFiles", outcome.totalIndexedFiles},
        {"indexGeneration", outcome.generation},
        {"offset", 0},
        {"pageSize", request.pageSize},
        {"sortField", tools3000::service::viewport::sortFieldToString(request.sortField)},
        {"sortDirection", request.ascending ? "asc" : "desc"},
        {"elapsedMs", elapsedMs},
        {"cancelled", false},
        {"indexBackend", "everything_ipc"},
        {"results", makeResultsArray(outcome.firstPage, isExternalClient)}
    };
}

nlohmann::json handleFetchViewportPage(const nlohmann::json& reqJson,
                                       const tools3000::service::pipe_auth::PipeClientAuthSession& authSession,
                                       const std::wstring& effectiveClientSid,
                                       bool isExternalClient) {
    const auto pageT0 = std::chrono::steady_clock::now();
    const uint64_t sid = reqJson.value("sessionId", uint64_t{0});
    const size_t offset = static_cast<size_t>(reqJson.value("offset", uint64_t{0}));
    const size_t limit = static_cast<size_t>(
        reqJson.value("limit", static_cast<uint64_t>(tools3000::service::viewport::kDefaultPageSize)));

    const ViewportPageOutcome slice = EverythingSearchBackend::instance().fetchViewportPage(
        sid, offset, limit, effectiveClientSid, &authSession);

    if (!slice.found || slice.stale) {
        return {
            {"success", false},
            {"stale", true},
            {"sessionId", sid},
            {"offset", offset},
            {"totalMatched", 0},
            {"results", nlohmann::json::array()}
        };
    }

    const auto elapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now() - pageT0).count();
    return {
        {"success", true},
        {"stale", false},
        {"sessionId", slice.sessionId},
        {"offset", slice.offset},
        {"totalMatched", slice.totalMatched},
        {"elapsedMs", elapsedMs},
        {"results", makeResultsArray(slice.items, isExternalClient)}
    };
}

nlohmann::json buildMemoryStats() {
    uint64_t wsBytes = 0;
    uint64_t privBytes = 0;
    querySelfMemoryUsage(wsBytes, privBytes);

    std::string mode;
    uint32_t idleTrimMinutes = 0;
    uint32_t idleStopMinutes = 0;
    {
        auto& policy = memoryPolicy();
        std::lock_guard<std::mutex> lock(policy.mutex);
        mode = policy.mode;
        idleTrimMinutes = policy.idleTrimMinutes;
        idleStopMinutes = policy.idleStopMinutes;
    }

    return {
        {"success", true},
        {"running", true},
        {"indexing", false},
        {"workingSetBytes", wsBytes},
        {"privateBytes", privBytes},
        {"memoryMode", mode},
        {"idleTrimMinutes", idleTrimMinutes},
        {"idleStopMinutes", idleStopMinutes},
        {"idleSeconds", 0},
        {"lastTrimmedAt", 0},
        {"serviceRunMode", serviceRunMode()},
        {"indexBackend", "everything_ipc"},
        {"everythingActive", true},
        {"mftDriveCount", 0},
        {"fallbackDriveCount", 0}
    };
}

nlohmann::json buildDbStats() {
    const auto diag = EverythingSearchBackend::instance().diagnostics();
    nlohmann::json volumesJson = nlohmann::json::array();
    volumesJson.push_back({
        {"drive", "*"},
        {"label", "Everything"},
        {"phase", "idle"},
        {"records", diag.totalItems},
        {"scanned", diag.totalItems},
        {"estimated", diag.totalItems},
        {"done", true},
        {"backend", "everything_ipc"}
    });
    return {
        {"success", true},
        {"dbPath", ""},
        {"dbSize", 0},
        {"timestamp", 0},
        {"totalRecords", diag.totalItems},
        {"volumeCount", 1},
        {"indexedVolumes", 1},
        {"totalVolumes", 1},
        {"exists", false},
        {"indexing", false},
        {"partialIndex", false},
        {"indexingDrives", nlohmann::json::array()},
        {"excludedDrives", nlohmann::json::array()},
        {"phase", "idle"},
        {"activeDrive", ""},
        {"activeVolumeLabel", ""},
        {"scannedRecords", diag.totalItems},
        {"estimatedRecords", diag.totalItems},
        {"progressPercent", 100},
        {"volumes", std::move(volumesJson)},
        {"initialWorkers", 0},
        {"dynamicWorkers", 0},
        {"rebuildInProgress", false},
        {"snapshotInProgress", false},
        {"serviceRunMode", serviceRunMode()},
        {"indexBackend", "everything_ipc"},
        {"everythingActive", true},
        {"everythingVersion", everythingVersionString(diag)},
        {"mftDriveCount", 0},
        {"fallbackDriveCount", 0},
        {"runHistoryCount", tools3000::service::db::RunHistoryManager::instance().size()},
        {"searchHistoryCount", tools3000::service::db::SearchHistoryManager::instance().size()}
    };
}

}  // namespace

bool startupProbe(const std::function<void()>& onActive, const std::function<void()>& onShutdown) {
    {
        std::lock_guard<std::mutex> lock(shutdownMutex());
        shutdownHandler() = onShutdown;
    }
    auto& backend = EverythingSearchBackend::instance();
    const bool active = backend.detect();
    if (active && onActive) onActive();
    return active;
}

bool isActive() {
    auto& backend = EverythingSearchBackend::instance();
    if (!backend.isActive()) return false;
    if (backend.consecutiveFailures() >= kMaxConsecutiveFailures) {
        backend.deactivate("too many consecutive Everything query failures");
        triggerShutdown();
        return false;
    }
    return true;
}

uint64_t totalIndexedItems() {
    return EverythingSearchBackend::instance().totalIndexedItems();
}

void hydrateResults(std::vector<SearchResult>& rows) {
    EverythingSearchBackend::hydrateResults(rows);
}

std::optional<nlohmann::json> tryHandleAction(
    const std::string& action,
    const nlohmann::json& reqJson,
    const tools3000::service::pipe_auth::PipeClientAuthSession& authSession,
    const std::wstring& effectiveClientSid,
    bool isExternalClient,
    HANDLE clientToken,
    bool isSameUserProcessSid) {

    if (action == "updateMemoryPolicy") {
        // 记住策略供 Everything 模式的 getMemoryStats 如实汇报；动作本身仍由原生分支处理。
        auto& policy = memoryPolicy();
        std::lock_guard<std::mutex> lock(policy.mutex);
        if (reqJson.contains("memoryMode") && reqJson["memoryMode"].is_string()) {
            policy.mode = reqJson["memoryMode"].get<std::string>();
        }
        if (reqJson.contains("idleTrimMinutes") && reqJson["idleTrimMinutes"].is_number_integer()) {
            policy.idleTrimMinutes = static_cast<uint32_t>(std::clamp<int64_t>(reqJson["idleTrimMinutes"].get<int64_t>(), 1, 120));
        }
        if (reqJson.contains("idleStopMinutes") && reqJson["idleStopMinutes"].is_number_integer()) {
            policy.idleStopMinutes = static_cast<uint32_t>(std::clamp<int64_t>(reqJson["idleStopMinutes"].get<int64_t>(), 5, 720));
        }
        return std::nullopt;
    }

    if (!isActive()) return std::nullopt;
    auto& backend = EverythingSearchBackend::instance();

    if (action == "getIndexGeneration") {
        return nlohmann::json{
            {"success", true},
            {"running", true},
            {"ready", true},
            {"indexGeneration", backend.refreshGeneration()},
            {"totalIndexedFiles", backend.totalIndexedItems()},
            {"indexBackend", "everything_ipc"}
        };
    }
    if (action == "getMemoryStats") return buildMemoryStats();
    if (action == "getDbStats") return buildDbStats();

    if (action == "rebuild" || action == "reindex") {
        return nlohmann::json{
            {"success", true},
            {"rebuilding", false},
            {"alreadyRunning", false},
            {"indexBackend", "everything_ipc"},
            {"note", "index is owned by Everything; nothing to rebuild"}
        };
    }
    if (action == "catchup" || action == "sync") {
        backend.refreshGeneration();
        return nlohmann::json{
            {"success", true},
            {"synced", true},
            {"updated", false},
            {"indexBackend", "everything_ipc"}
        };
    }
    if (action == "syncVolumes") {
        return nlohmann::json{{"success", true}, {"mounted", 0}, {"indexBackend", "everything_ipc"}};
    }
    if (action == "saveSnapshot") {
        // Everything 负责增量维护，落盘 Tools3000 快照只会制造第二份索引。
        return nlohmann::json{{"success", true}, {"skipped", true}, {"indexBackend", "everything_ipc"}};
    }
    if (action == "trimMemory") {
        return nlohmann::json{
            {"success", true},
            {"running", true},
            {"skipped", true},
            {"indexBackend", "everything_ipc"}
        };
    }
    if (action == "closeViewport") {
        const uint64_t sid = reqJson.value("sessionId", uint64_t{0});
        backend.closeViewport(sid, effectiveClientSid);
        return nlohmann::json{{"success", true}};
    }
    if (action == "openViewport") {
        return handleOpenViewport(reqJson, authSession, effectiveClientSid, isExternalClient,
                                  clientToken, isSameUserProcessSid);
    }
    if (action == "fetchViewportPage") {
        return handleFetchViewportPage(reqJson, authSession, effectiveClientSid, isExternalClient);
    }

    return std::nullopt;
}

std::vector<SearchResult> searchNames(const std::wstring& query,
                                      const SearchParseOptions& parseOpts,
                                      const SearchExcludeOptions& excludeOpts,
                                      const std::vector<char>& drives,
                                      size_t limit,
                                      const MftParser::CancellationCheck& isCancelled) {
    return EverythingSearchBackend::instance().searchNames(
        query, parseOpts, excludeOpts, drives, limit, isCancelled);
}

std::vector<ContentCandidate> collectContentCandidates(
    const SearchExpression& fileFilterExpr,
    const ContentCandidateOptions& options,
    const tools3000::service::pipe_auth::PipeClientAuthSession& authSession,
    const std::unordered_set<std::wstring>& inheritedScanned,
    const MftParser::CancellationCheck& isCancelled) {

    std::vector<ContentCandidate> candidates =
        EverythingSearchBackend::instance().collectContentCandidates(fileFilterExpr, options, isCancelled);
    std::erase_if(candidates, [&](const ContentCandidate& cand) {
        if (!tools3000::service::pipe_auth::isPathAllowedForClient(cand.fullPath, authSession)) return true;
        return !inheritedScanned.empty() &&
               inheritedScanned.find(normalizeCandidatePathKey(cand.fullPath)) != inheritedScanned.end();
    });
    return candidates;
}

bool shouldSkipContentCandidate(const std::wstring& fullPath, const SearchExcludeOptions& excludeOpts) {
    if (!isActive()) return false;
    const DWORD attrs = GetFileAttributesW(fullPath.c_str());
    if (attrs == INVALID_FILE_ATTRIBUTES) return true;
    if (tools3000::service::content::isCloudPlaceholderAttributes(attrs)) return true;
    if (excludeOpts.excludeHidden && (attrs & FILE_ATTRIBUTE_HIDDEN)) return true;
    if (excludeOpts.excludeSystem && (attrs & FILE_ATTRIBUTE_SYSTEM)) return true;
    return false;
}

}  // namespace tools3000::service::everything
