#include <windows.h>
#include <iostream>
#include <algorithm>
#include <array>
#include <filesystem>
#include <iterator>
#include <memory>
#include <chrono>
#include <cctype>
#include <string>
#include <thread>
#include <atomic>
#include <vector>
#include <future>
#include <mutex>
#include <shared_mutex>
#include <string_view>
#include <dbt.h>
#include <sddl.h>
#include <shellapi.h>
#include <shlobj.h>
#include <userenv.h>
#include <wtsapi32.h>
#include <psapi.h>
#include <spdlog/spdlog.h>
#include <spdlog/sinks/base_sink.h>
#include <spdlog/sinks/stdout_color_sinks.h>
#include <cwctype>
#include <optional>
#include <unordered_map>
#include <unordered_set>
#include <nlohmann/json.hpp>
#include "MftParser.h"
#include "../common/AtomicFile.h"
#include "FolderIndexPipeHandlers.h"
#include "SensitivePathGuard.h"
#include "ServiceLifecyclePolicy.h"
#include "ServiceMemoryPolicy.h"
#include "ServiceRuntimeSupport.h"
#include "PersistenceMetrics.h"
#include "VolumeIndexPolicy.h"
#include "QueryThreadPool.h"
#include "AppLauncherCatalog.h"
#include "PipeProtocol.h"
#include "PipeEndpoint.h"
#include "PipeClientAuth.h"
#include "ExternalApiPolicy.h"
#include "SearchCancellation.h"
#include "SearchHistoryProtocol.h"
#include "SearchRequestLimits.h"
#include "ViewportSession.h"
#include "content/ContentSearchEngine.h"
#include "content/ContentSearchPolicy.h"
#include "content/ContentPlanCache.h"
#include "content/ContentMatchUtils.h"
#include "content/ContentTextCache.h"
#include "content/OutOfProcessIFilterRunner.h"
#include "db/RunHistoryManager.h"
#include "db/SearchHistoryManager.h"
#include "db/DatabaseManager.h"

#define SERVICE_NAME L"Tools3000_SearchService"

SERVICE_STATUS        g_ServiceStatus = {0};
SERVICE_STATUS_HANDLE g_StatusHandle = NULL;
std::mutex            g_ServiceStatusMutex;
HANDLE                g_ServiceStopEvent = INVALID_HANDLE_VALUE;
std::atomic<bool>     g_IsRunning{false};
std::atomic<bool>     g_ShutdownSnapshotFlushed{false};
std::atomic<bool>     g_RunningAsWindowsService{false};

std::shared_mutex g_ParsersMutex;
std::vector<std::shared_ptr<MftParser>> g_MftParsers;

// 所有会触碰 MftParser 的后台工作都由服务拥有。服务退出时先请求停止并 join，
// 再销毁解析器，禁止任何 detached worker 越过对象生命周期。
std::mutex g_BackgroundJobMutex;
std::jthread g_RebuildJob;
std::jthread g_SnapshotJob;
std::atomic<bool> g_RebuildInProgress{false};
std::atomic<bool> g_SnapshotInProgress{false};
std::atomic<int> g_InitialIndexWorkers{0};
std::atomic<int> g_DynamicIndexWorkers{0};
tools3000::service::lifecycle::SafeDynamicThreadRegistry g_DynamicWorkers;
std::atomic<HWND> g_HotplugWindow{nullptr};
std::atomic<DWORD> g_KnownDriveMask{0};
std::atomic<bool> g_AcceptBackgroundJobs{true};
// The per-user pipe is published before expensive volume work. Until this flag
// flips, workers return an explicit initializing response and never touch the
// parser vector while it is being assembled.
std::atomic<bool> g_SearchIndexReady{false};
std::atomic<bool> g_ParsersAssembled{false};
tools3000::service::volume_policy::VolumeNotifyRegistry g_VolumeNotifyRegistry;
tools3000::service::volume_policy::IndexExcludeStore g_IndexExcludeStore;
std::jthread g_PipePokeJob;

std::string g_SearchPipeName;
std::wstring g_SearchClientSid;
std::string g_CompatTokenPipeName;
std::wstring g_CompatTokenClientSid;
bool g_UseKernelServicePipeSddl = false;
std::string g_IsolatedPortableToken;
std::wstring g_CustomDbDir;

namespace {

using tools3000::service::content::AdaptiveContentIoState;
using tools3000::service::content::CachedContentCandidatePlan;
constexpr size_t ProgressiveFollowupMaxBatchHits = 60;

tools3000::service::content::ContentPlanCacheStore g_ContentPlanStore;

std::wstring normalizeCandidatePathKey(std::wstring_view path) {
    return tools3000::service::content::normalizeContentCandidatePathKey(path);
}

void invalidateContentPlanCache(
    tools3000::service::content::ContentPlanInvalidationReason reason =
        tools3000::service::content::ContentPlanInvalidationReason::VolumeMountOrUnload) {
    (void)g_ContentPlanStore.invalidate(reason);
}

void clearAllContentCachesForTrim(bool clearSlowFileBreaker = false) {
    g_ContentPlanStore.clearAllForTrim();
    if (clearSlowFileBreaker) {
        tools3000::service::content::SlowFileCircuitBreaker::instance().clear();
    }
}

enum class ServiceMemoryMode : int {
    FullResident = 0,
    IdleTrim = 1,
    IdleStop = 2,
};

ServiceMemoryMode parseServiceMemoryMode(std::string_view value) noexcept {
    if (value == "full_resident") return ServiceMemoryMode::FullResident;
    if (value == "idle_stop") return ServiceMemoryMode::IdleStop;
    return ServiceMemoryMode::IdleTrim;
}

const char* serviceMemoryModeToString(ServiceMemoryMode mode) noexcept {
    switch (mode) {
        case ServiceMemoryMode::FullResident: return "full_resident";
        case ServiceMemoryMode::IdleStop: return "idle_stop";
        case ServiceMemoryMode::IdleTrim:
        default: return "idle_trim";
    }
}

std::atomic<int> g_MemoryMode{static_cast<int>(ServiceMemoryMode::IdleTrim)};
std::atomic<uint32_t> g_IdleTrimMinutes{2};
std::atomic<uint32_t> g_IdleStopMinutes{30};
std::atomic<uint64_t> g_LastUserActivityTick{0};
std::atomic<uint64_t> g_ActivityEpoch{0};
std::atomic<uint64_t> g_LastTrimmedAtMs{0};
std::atomic<uint64_t> g_LastTrimMonotonicTick{0};
std::atomic<bool> g_TrimmedDuringIdle{false};
std::atomic<int> g_InFlightUserQueries{0};
std::atomic<size_t> g_MainPipeWorkerCount{tools3000::service::lifecycle::kMinMainPipeWorkers};
tools3000::service::lifecycle::QueryConcurrencyGate g_QueryConcurrencyGate;
std::mutex g_MemoryTrimMutex;
tools3000::service::PersistenceCursorTracker g_PersistenceTracker;

using tools3000::service::folder_pipe::selectActiveSearchVolumes;

struct ScopedInFlightUserQuery {
    ScopedInFlightUserQuery() noexcept {
        g_InFlightUserQueries.fetch_add(1, std::memory_order_acq_rel);
    }
    ~ScopedInFlightUserQuery() noexcept {
        g_InFlightUserQueries.fetch_sub(1, std::memory_order_acq_rel);
    }
    ScopedInFlightUserQuery(const ScopedInFlightUserQuery&) = delete;
    ScopedInFlightUserQuery& operator=(const ScopedInFlightUserQuery&) = delete;
};

void setAllParsersColdUsnBatching(bool enabled) {
    std::vector<std::shared_ptr<MftParser>> parsers;
    {
        std::shared_lock<std::shared_mutex> lock(g_ParsersMutex);
        parsers = g_MftParsers;
    }
    for (const auto& parser : parsers) {
        if (parser) {
            parser->setColdUsnBatchingEnabled(enabled);
        }
    }
}

size_t flushAllPendingUsnChanges() {
    std::vector<std::shared_ptr<MftParser>> parsers;
    {
        std::shared_lock<std::shared_mutex> lock(g_ParsersMutex);
        parsers = g_MftParsers;
    }
    size_t totalFlushed = 0;
    for (const auto& parser : parsers) {
        if (parser) {
            totalFlushed += parser->flushPendingUsnChanges();
        }
    }
    if (totalFlushed > 0) {
        // 日常后台增量 USN flush 绝不误杀进行中的渐进 planId 缓存（由 90s TTL 自然刷新）
        invalidateContentPlanCache(
            tools3000::service::content::ContentPlanInvalidationReason::RoutineUsnFlush);
    }
    return totalFlushed;
}

void markUserActivity() noexcept {
    g_ActivityEpoch.fetch_add(1, std::memory_order_acq_rel);
    g_LastUserActivityTick.store(GetTickCount64(), std::memory_order_release);
    const bool wasTrimmed = g_TrimmedDuringIdle.exchange(false, std::memory_order_acq_rel);
    if (wasTrimmed) {
        try {
            setAllParsersColdUsnBatching(false);
        } catch (...) {
        }
    }
}

uint64_t currentEpochMillis() noexcept {
    return static_cast<uint64_t>(
        std::chrono::duration_cast<std::chrono::milliseconds>(
            std::chrono::system_clock::now().time_since_epoch()).count());
}

void querySelfMemoryUsage(uint64_t& outWorkingSetBytes, uint64_t& outPrivateBytes) noexcept {
    outWorkingSetBytes = 0;
    outPrivateBytes = 0;
    PROCESS_MEMORY_COUNTERS_EX pmc{};
    pmc.cb = sizeof(pmc);
    if (K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            reinterpret_cast<PROCESS_MEMORY_COUNTERS*>(&pmc),
            sizeof(pmc))) {
        outWorkingSetBytes = static_cast<uint64_t>(pmc.WorkingSetSize);
        outPrivateBytes = static_cast<uint64_t>(pmc.PrivateUsage);
    }
}

void recordPersistedUsns(const std::vector<MftParser*>& rawParsers) {
    g_PersistenceTracker.recordPersisted(rawParsers);
}

using tools3000::service::ParserMemoryBreakdown;
using tools3000::service::PersistenceDeltaMetrics;
using tools3000::service::collectParserMemoryBreakdown;
using tools3000::service::toRawParserPointers;
using tools3000::service::groupVolumesByPhysicalDisk;
using tools3000::service::groupContainsRotationalDisk;

PersistenceDeltaMetrics computePersistenceDeltaMetrics(
    const std::vector<MftParser*>& rawParsers,
    bool probeJournalWrapBounds) {
    return g_PersistenceTracker.computeMetrics(rawParsers, probeJournalWrapBounds);
}

std::optional<CachedContentCandidatePlan> lookupCachedContentPlan(
    uint64_t planId, std::string_view signature) {
    return g_ContentPlanStore.lookupPlan(planId, signature);
}

std::unordered_set<std::wstring> lookupPlanAnchorScannedPaths(
    uint64_t requestedPlanId, std::string_view signature) {
    return g_ContentPlanStore.lookupAnchorScannedPaths(requestedPlanId, signature);
}

uint64_t storeCachedContentPlan(
    std::string signature,
    std::shared_ptr<const std::vector<ContentCandidate>> candidates,
    size_t baseCursorOffset = 0,
    std::unordered_set<std::wstring> inheritedScannedPaths = {}) {
    return g_ContentPlanStore.storePlan(
        std::move(signature), std::move(candidates), baseCursorOffset, std::move(inheritedScannedPaths));
}

void recordPlanScannedRange(
    uint64_t planId,
    const std::vector<ContentCandidate>& candidates,
    size_t localStart,
    size_t localEnd,
    const std::unordered_set<size_t>* deferredExcluded = nullptr,
    const std::vector<size_t>* extraCompletedIndices = nullptr) {
    g_ContentPlanStore.recordScannedRange(
        planId, candidates, localStart, localEnd, deferredExcluded, extraCompletedIndices);
}

void storeBothModeNameRemainder(
    uint64_t planId, std::string signature, std::vector<SearchResult> remainingNames, size_t nextOffset) {
    g_ContentPlanStore.storeBothRemainder(planId, std::move(signature), std::move(remainingNames), nextOffset);
}

void rebindBothModeNameRemainderPlanId(uint64_t oldPlanId, uint64_t newPlanId, std::string_view signature) {
    g_ContentPlanStore.rebindBothRemainderPlanId(oldPlanId, newPlanId, signature);
}

std::vector<SearchResult> consumeBothModeNameRemainder(
    uint64_t planId, std::string_view signature, size_t maxCount, bool& outHasMoreNames) {
    return g_ContentPlanStore.consumeBothRemainder(planId, signature, maxCount, outHasMoreNames);
}

std::wstring expandQueryEnvForClient(
    const std::wstring& input,
    HANDLE hClientToken,
    bool isSameUserProcessSid
) {
    if (input.find(L'%') == std::wstring::npos) {
        return input;
    }
    constexpr DWORD kMaxExpandedChars = 4096;
    std::vector<wchar_t> buf(kMaxExpandedChars, L'\0');
    if (hClientToken != nullptr && hClientToken != INVALID_HANDLE_VALUE) {
        if (ExpandEnvironmentStringsForUserW(hClientToken, input.c_str(), buf.data(), kMaxExpandedChars)) {
            buf.back() = L'\0';
            std::wstring expanded(buf.data());
            if (!expanded.empty()) {
                return expanded;
            }
        }
    } else if (isSameUserProcessSid || !tools3000::service::pipe_auth::isCurrentProcessLocalSystem()) {
        const DWORD n = ExpandEnvironmentStringsW(input.c_str(), buf.data(), kMaxExpandedChars);
        if (n > 0 && n <= kMaxExpandedChars) {
            return std::wstring(buf.data(), static_cast<size_t>(n - 1));
        }
    }
    return input;
}

}  // namespace

std::string WStringToString(const std::wstring& wstr);
void RequestServiceShutdown();
void flushHistoryAndSaveSnapshotIfNeeded(bool forceSave);

namespace {

std::wstring resolveServiceDbPath() {
    return tools3000::service::runtime_support::resolveServiceDbPath(g_CustomDbDir);
}

constexpr DWORD kServiceShutdownHardTimeoutMs = 6000;
std::atomic_flag g_ShutdownHardWatchdogArmed = ATOMIC_FLAG_INIT;
std::atomic<HANDLE> g_ShutdownWatchdogCancelEvent{nullptr};

/// 为 Windows 关机/注销/SCM SERVICE_CONTROL_SHUTDOWN 挂载独立 6000ms 硬超时熔断看门狗
/// （严格小于 SCM 20s 关机死线，确保磁盘繁忙或线程卡滞时搜索服务绝不拖死系统关机）。
void armServiceShutdownHardWatchdog(const char* triggerReason) noexcept {
    if (g_ShutdownHardWatchdogArmed.test_and_set(std::memory_order_acq_rel)) {
        return;
    }
    HANDLE cancelEv = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    g_ShutdownWatchdogCancelEvent.store(cancelEv, std::memory_order_release);
    try {
        std::thread([cancelEv, triggerReason]() {
            DWORD waitRes = WAIT_TIMEOUT;
            if (cancelEv) {
                waitRes = WaitForSingleObject(cancelEv, kServiceShutdownHardTimeoutMs);
            } else {
                Sleep(kServiceShutdownHardTimeoutMs);
            }
            if (waitRes == WAIT_TIMEOUT) {
                try {
                    spdlog::error(
                        "Search service shutdown hard watchdog expired after {}ms (trigger={}); forcing TerminateProcess.",
                        kServiceShutdownHardTimeoutMs,
                        triggerReason ? triggerReason : "unknown");
                    if (auto lg = spdlog::default_logger()) {
                        lg->flush();
                    }
                } catch (...) {
                }
                TerminateProcess(GetCurrentProcess(), 0);
            }
            if (cancelEv) {
                CloseHandle(cancelEv);
            }
        }).detach();
    } catch (...) {
        if (cancelEv) {
            g_ShutdownWatchdogCancelEvent.store(nullptr, std::memory_order_release);
            CloseHandle(cancelEv);
        }
    }
}

void disarmServiceShutdownHardWatchdog() noexcept {
    if (HANDLE ev = g_ShutdownWatchdogCancelEvent.exchange(nullptr, std::memory_order_acq_rel)) {
        SetEvent(ev);
    }
}

BOOL WINAPI StandaloneConsoleCtrlHandler(DWORD ctrlType) {
    switch (ctrlType) {
        case CTRL_SHUTDOWN_EVENT:
        case CTRL_LOGOFF_EVENT:
            armServiceShutdownHardWatchdog("ConsoleCtrlShutdown");
            [[fallthrough]];
        case CTRL_CLOSE_EVENT:
        case CTRL_C_EVENT:
        case CTRL_BREAK_EVENT:
            spdlog::info("Standalone service received console control event ({}); flushing search index snapshot.", ctrlType);
            flushHistoryAndSaveSnapshotIfNeeded(false);
            RequestServiceShutdown();
            for (int i = 0; i < 40 && g_SearchIndexReady.load(std::memory_order_acquire); ++i) {
                Sleep(50);
            }
            return TRUE;
        default:
            return FALSE;
    }
}

}  // namespace

bool configurePipeEndpoint(DWORD argc, wchar_t** argv) {
    std::string token;
    std::wstring sid;
    bool isolatedPortable = false;
    bool hasTokenArg = false;
    bool hasSidArg = false;
    g_CustomDbDir.clear();

    for (DWORD index = 0; index < argc; ++index) {
        const std::wstring_view arg = argv[index] ? argv[index] : L"";
        constexpr std::wstring_view tokenPrefix = L"--pipe-token=";
        constexpr std::wstring_view sidPrefix = L"--client-sid=";
        constexpr std::wstring_view dbDirPrefix = L"--db-dir=";
        if (arg.starts_with(tokenPrefix)) {
            hasTokenArg = true;
            token = WStringToString(std::wstring(arg.substr(tokenPrefix.size())));
        } else if (arg.starts_with(sidPrefix)) {
            hasSidArg = true;
            sid = std::wstring(arg.substr(sidPrefix.size()));
        } else if (arg.starts_with(dbDirPrefix)) {
            g_CustomDbDir = std::wstring(arg.substr(dbDirPrefix.size()));
            while (g_CustomDbDir.size() >= 2 &&
                   g_CustomDbDir.front() == L'"' &&
                   g_CustomDbDir.back() == L'"') {
                g_CustomDbDir = g_CustomDbDir.substr(1, g_CustomDbDir.size() - 2);
            }
        } else if (arg == L"--portable-isolated") {
            isolatedPortable = true;
        }
    }

    PSID parsedSid = nullptr;
    const bool sidValid = !sid.empty() && ConvertStringSidToSidW(sid.c_str(), &parsedSid) != FALSE;
    if (parsedSid) LocalFree(parsedSid);
    const auto tokenPipe = tools3000::service::pipe_endpoint::makePipeName(token);

    if ((hasSidArg && !sidValid) || (hasTokenArg && !tokenPipe)) {
        spdlog::error("Search service received malformed per-user IPC endpoint arguments");
        return false;
    }

    g_CompatTokenPipeName.clear();
    g_CompatTokenClientSid.clear();

    if (isolatedPortable) {
        if (!sidValid || !tokenPipe) {
            spdlog::error("Isolated portable search service requires valid --pipe-token and --client-sid");
            return false;
        }
        g_UseKernelServicePipeSddl = false;
        g_SearchPipeName = *tokenPipe;
        g_SearchClientSid = std::move(sid);
        g_IsolatedPortableToken = token;
        return true;
    }

    if (tools3000::service::pipe_auth::isCurrentProcessLocalSystem()) {
        // SCM LocalSystem mode: always publish the immutable kernel-authenticated pipe so
        // resetting/importing `config.json` never breaks connectivity (`HIGH-10`).
        g_UseKernelServicePipeSddl = true;
        g_SearchPipeName = std::string(tools3000::service::pipe_endpoint::KernelAuthPipeName);
        g_SearchClientSid.clear();
        if (sidValid && tokenPipe) {
            g_CompatTokenPipeName = *tokenPipe;
            g_CompatTokenClientSid = std::move(sid);
        }
        return true;
    }

    // Standalone / portable user mode: derive deterministic per-SID endpoint from immutable Windows SID.
    std::wstring effectiveSid = sidValid ? sid : tools3000::service::pipe_auth::queryCurrentProcessUserSidString();
    PSID verifySelfSid = nullptr;
    const bool effectiveSidOk = !effectiveSid.empty() &&
                                ConvertStringSidToSidW(effectiveSid.c_str(), &verifySelfSid) != FALSE;
    if (verifySelfSid) LocalFree(verifySelfSid);
    const auto sidPipe = tools3000::service::pipe_endpoint::makeUserSidPipeName(effectiveSid);
    if (!effectiveSidOk || !sidPipe) {
        spdlog::error("Search service unable to resolve valid user SID endpoint");
        return false;
    }

    g_UseKernelServicePipeSddl = false;
    g_SearchPipeName = *sidPipe;
    g_SearchClientSid = effectiveSid;
    if (tokenPipe && *tokenPipe != g_SearchPipeName) {
        g_CompatTokenPipeName = *tokenPipe;
        g_CompatTokenClientSid = effectiveSid;
    }
    return true;
}

std::vector<std::shared_ptr<MftParser>> snapshotParsers() {
    std::shared_lock<std::shared_mutex> lock(g_ParsersMutex);
    return g_MftParsers;
}

void registerVolumeDeviceNotify(const std::shared_ptr<MftParser>& parser) {
    if (!parser) return;
    try {
        HANDLE hVol = parser->getVolumeHandle();
        if (hVol == INVALID_HANDLE_VALUE || hVol == nullptr) return;
        if (g_RunningAsWindowsService.load(std::memory_order_acquire) && g_StatusHandle != nullptr) {
            (void)g_VolumeNotifyRegistry.registerVolumeHandleKey(
                g_StatusHandle, DEVICE_NOTIFY_SERVICE_HANDLE, parser->getVolumeKey(), hVol, parser->getDriveLetter());
        } else if (HWND hwnd = g_HotplugWindow.load(std::memory_order_acquire); hwnd != nullptr) {
            (void)g_VolumeNotifyRegistry.registerVolumeHandleKey(
                hwnd, DEVICE_NOTIFY_WINDOW_HANDLE, parser->getVolumeKey(), hVol, parser->getDriveLetter());
        }
    } catch (...) {
    }
}

void unloadVolumeKeysAsync(const std::vector<std::string>& keys, const char* reason) {
    if (keys.empty()) return;
    std::unordered_set<std::string> keySet(keys.begin(), keys.end());
    for (const auto& k : keySet) g_VolumeNotifyRegistry.unregisterVolumeKey(k);
    std::vector<std::shared_ptr<MftParser>> removed;
    {
        std::unique_lock<std::shared_mutex> lock(g_ParsersMutex);
        auto it = g_MftParsers.begin();
        while (it != g_MftParsers.end()) {
            if (*it && keySet.find((*it)->getVolumeKey()) != keySet.end()) {
                removed.push_back(std::move(*it));
                it = g_MftParsers.erase(it);
            } else {
                ++it;
            }
        }
    }
    for (auto& p : removed) {
        if (p) {
            spdlog::info("Releasing and unloading volume {} ({})", p->getVolumeKey(), reason);
            p->releaseVolumeHandleForRemoval();
        }
    }
    if (!removed.empty()) {
        invalidateContentPlanCache(
            tools3000::service::content::ContentPlanInvalidationReason::VolumeMountOrUnload);
        const bool launched = g_DynamicWorkers.tryLaunch([toDrop = std::move(removed)]() mutable {
            for (auto& p : toDrop) {
                if (p) {
                    try {
                        p->StopListening();
                    } catch (...) {
                    }
                }
            }
            toDrop.clear();
        });
        if (!launched) {
            // 服务已在停机通道中拒绝新增后台线程：绝不泄漏或往已关停队列强塞 std::thread
            spdlog::debug("unloadVolumeKeysAsync skipped async worker launch because service is stopping");
        }
    }
}

void handleVolumeDeviceEvent(DWORD eventType, LPVOID eventData) {
    namespace vp = tools3000::service::volume_policy;
    const auto action = vp::classifyDeviceEvent(eventType);
    const auto keys = g_VolumeNotifyRegistry.resolveVolumeKeysFromBroadcast(reinterpret_cast<const DEV_BROADCAST_HDR*>(eventData));
    if (action == vp::DeviceRemovalAction::ReleaseHandleForQueryRemove) {
        const auto parsers = snapshotParsers();
        for (const auto& k : keys) {
            g_VolumeNotifyRegistry.unregisterVolumeKeyForQueryRemove(k);
            for (const auto& p : parsers) {
                if (p && p->getVolumeKey() == k) {
                    spdlog::info("DBT_DEVICEQUERYREMOVE on volume {}: released handle (closed={})",
                                 k, p->releaseVolumeHandleForRemoval() ? "true" : "false");
                }
            }
        }
    } else if (action == vp::DeviceRemovalAction::RestoreAfterQueryRemoveFailed) {
        if (keys.empty() || !g_IsRunning.load(std::memory_order_acquire) || !g_AcceptBackgroundJobs.load(std::memory_order_acquire)) return;
        (void)g_DynamicWorkers.tryLaunch([keys]() {
            try {
                for (const auto& p : snapshotParsers()) {
                    if (!p || !p->isVolumeRemoved()) continue;
                    if (!g_IsRunning.load(std::memory_order_acquire) || !g_AcceptBackgroundJobs.load(std::memory_order_acquire)) break;
                    if (g_IndexExcludeStore.isExcludedVolume(p->getVolumeKey(), p->getDriveLetter())) continue;
                    if (std::find(keys.begin(), keys.end(), p->getVolumeKey()) != keys.end() && p->reopenVolumeHandleAndResume()) {
                        registerVolumeDeviceNotify(p);
                        spdlog::info("DBT_DEVICEQUERYREMOVEFAILED on volume {}: restored handle and USN listener", p->getVolumeKey());
                    }
                }
            } catch (const std::exception& e) {
                spdlog::error("DBT_DEVICEQUERYREMOVEFAILED restore worker failed: {}", e.what());
            } catch (...) {
                spdlog::error("DBT_DEVICEQUERYREMOVEFAILED restore worker failed with unknown exception");
            }
        });
    } else if (action == vp::DeviceRemovalAction::UnloadRemovedVolume && !keys.empty()) {
        unloadVolumeKeysAsync(keys, "DBT_DEVICEREMOVECOMPLETE");
    }
}

tools3000::service::folder_pipe::FolderIndexPipeContext makeFolderPipeContext() {
    return tools3000::service::folder_pipe::FolderIndexPipeContext{
        &g_ParsersMutex,
        &g_MftParsers,
        []() { return snapshotParsers(); },
        []() {
            invalidateContentPlanCache(
                tools3000::service::content::ContentPlanInvalidationReason::VolumeMountOrUnload);
        },
        [](const std::string& volumeKey) { g_VolumeNotifyRegistry.unregisterVolumeKey(volumeKey); }
    };
}

using tools3000::service::folder_pipe::collectAggregatedVolumeTelemetry;

tools3000::service::volume_policy::PartialQueryReadiness evaluateCurrentQueryReadiness(
    const std::vector<char>& requestedDrives) {
    return tools3000::service::folder_pipe::evaluateQueryReadinessWithExternal(
        snapshotParsers(),
        g_ParsersAssembled.load(std::memory_order_acquire),
        requestedDrives,
        g_InitialIndexWorkers.load(std::memory_order_acquire) > 0);
}

bool mountDynamicVolumeDescriptorAsync(const tools3000::common::volume_mount::VolumeDescriptor& desc) {
    if (desc.volumeKey.empty() || desc.mountRoot.empty()) return false;
    if (g_IndexExcludeStore.isExcludedVolume(desc.volumeKey, desc.driveLetter)) return false;
    if (!g_IsRunning.load(std::memory_order_acquire) ||
        !g_AcceptBackgroundJobs.load(std::memory_order_acquire)) return false;

    {
        std::shared_lock<std::shared_mutex> lock(g_ParsersMutex);
        for (const auto& existing : g_MftParsers) {
            if (existing && existing->getVolumeKey() == desc.volumeKey) return false;
        }
    }

    auto parser = std::make_shared<MftParser>();
    parser->setRealTimeValidation(true);
    if (!parser->Initialize(desc)) return false;
    registerVolumeDeviceNotify(parser);

    {
        std::unique_lock<std::shared_mutex> lock(g_ParsersMutex);
        if (!g_IsRunning.load(std::memory_order_acquire) ||
            !g_AcceptBackgroundJobs.load(std::memory_order_acquire)) return false;
        for (const auto& existing : g_MftParsers) {
            if (existing && existing->getVolumeKey() == desc.volumeKey) return false;
        }
        g_MftParsers.push_back(parser);
    }

    const std::string volKey = desc.volumeKey;
    g_DynamicIndexWorkers.fetch_add(1, std::memory_order_acq_rel);
    const bool launched = g_DynamicWorkers.tryLaunch([parser, volKey]() {
        struct ScopedDynamicCountGuard {
            ~ScopedDynamicCountGuard() noexcept {
                g_DynamicIndexWorkers.fetch_sub(1, std::memory_order_acq_rel);
            }
        } countGuard;
        try {
            parser->EnumerateFiles();
            if (g_IsRunning.load(std::memory_order_acquire) &&
                g_AcceptBackgroundJobs.load(std::memory_order_acquire)) {
                parser->StartListening();
            }
            invalidateContentPlanCache(
                tools3000::service::content::ContentPlanInvalidationReason::VolumeMountOrUnload);
            spdlog::info("Dynamically indexed volume {}", volKey);
        } catch (const std::exception& e) {
            spdlog::error("Dynamic indexing failed on volume {}: {}", volKey, e.what());
        } catch (...) {
            spdlog::error("Dynamic indexing failed on volume {} with unknown exception", volKey);
        }
    });
    if (!launched) {
        g_DynamicIndexWorkers.fetch_sub(1, std::memory_order_acq_rel);
        return false;
    }
    return true;
}

bool mountDynamicVolumeAsync(char driveLetter) {
    if (!std::isalpha(static_cast<unsigned char>(driveLetter))) return false;
    const char upperDrive = static_cast<char>(std::toupper(static_cast<unsigned char>(driveLetter)));
    if ((GetLogicalDrives() & (1u << (upperDrive - 'A'))) == 0u) return false;
    const std::wstring root{static_cast<wchar_t>(upperDrive), L':', L'\\'};
    const UINT dt = GetDriveTypeW(root.c_str());
    // DRIVE_REMOTE 映射网络盘统一经用户会话 UserFolderIndexWorker 采集同步（避开 Session 0 隔离且防止便携模式重复扫描）
    if (dt != DRIVE_FIXED && dt != DRIVE_REMOVABLE && dt != DRIVE_RAMDISK) return false;
    auto desc = tools3000::common::volume_mount::makeDriveVolumeDescriptor(upperDrive);
    desc.driveType = dt;
    return mountDynamicVolumeDescriptorAsync(desc);
}

size_t ensureRequestedDrivesMounted(const std::vector<char>& drives) {
    size_t mounted = 0;
    for (char d : drives) if (mountDynamicVolumeAsync(d)) ++mounted;
    return mounted;
}

size_t ensureRequestedVolumeKeysMounted(const std::vector<std::string>& keys) {
    namespace vm = tools3000::common::volume_mount;
    size_t mounted = 0;
    std::vector<vm::VolumeDescriptor> cachedMounts;
    bool mountsQueried = false;
    for (const auto& k : keys) {
        if (vm::isDriveLetterVolumeKey(k)) {
            if (mountDynamicVolumeAsync(k[0])) ++mounted;
        } else if (!k.empty()) {
            if (!mountsQueried) {
                cachedMounts = vm::enumerateMountPointFixedVolumes(/*populateStats=*/false);
                mountsQueried = true;
            }
            for (const auto& desc : cachedMounts) {
                if (desc.volumeKey == k && mountDynamicVolumeDescriptorAsync(desc)) {
                    ++mounted;
                    break;
                }
            }
        }
    }
    return mounted;
}

size_t pruneRemovedVolumes() {
    return tools3000::service::folder_pipe::pruneRemovedVolumes(makeFolderPipeContext());
}

void handleDeviceHotplugChange() {
    if (!g_IsRunning.load(std::memory_order_acquire) ||
        !g_AcceptBackgroundJobs.load(std::memory_order_acquire)) return;

    pruneRemovedVolumes();

    const DWORD currentMask = GetLogicalDrives();
    const DWORD prevMask = g_KnownDriveMask.exchange(currentMask, std::memory_order_acq_rel);
    const DWORD addedMask = currentMask & ~prevMask;
    for (char drive = 'A'; drive <= 'Z'; ++drive) {
        if (!(addedMask & (1u << (drive - 'A')))) continue;
        const std::wstring root{static_cast<wchar_t>(drive), L':', L'\\'};
        const UINT driveType = GetDriveTypeW(root.c_str());
        if (driveType != DRIVE_REMOVABLE && driveType != DRIVE_FIXED) continue;
        wchar_t fsName[MAX_PATH] = {};
        if (GetVolumeInformationW(root.c_str(), nullptr, 0, nullptr, nullptr, nullptr,
                                  fsName, static_cast<DWORD>(std::size(fsName))) &&
            _wcsicmp(fsName, L"NTFS") == 0) {
            spdlog::info("Detected hotplugged NTFS volume {}:, starting MFT index", drive);
            mountDynamicVolumeAsync(drive);
        }
    }
    // 同步探测新增的无盘符本地固定目录挂载卷（如 mountvol 动态挂载新卷）
    for (const auto& desc : tools3000::common::volume_mount::enumerateMountPointFixedVolumes(/*populateStats=*/false)) {
        if (!g_IndexExcludeStore.isExcludedVolume(desc.volumeKey, desc.driveLetter)) {
            (void)mountDynamicVolumeDescriptorAsync(desc);
        }
    }
}

LRESULT CALLBACK HotplugSinkWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    constexpr UINT_PTR kDebounceTimerId = 1;
    switch (msg) {
        case WM_QUERYENDSESSION:
            // 0ms 立即放行系统关机/注销，严禁注册 ShutdownBlockReasonCreate 阻塞系统关机界面
            return TRUE;
        case WM_ENDSESSION:
            if (wParam != FALSE) {
                armServiceShutdownHardWatchdog("WM_ENDSESSION");
                spdlog::info("Service hotplug window received WM_ENDSESSION (lParam=0x{:X}); flushing search index snapshot.",
                             static_cast<uint64_t>(lParam));
                flushHistoryAndSaveSnapshotIfNeeded(false);
                RequestServiceShutdown();
            }
            return 0;
        case WM_DEVICECHANGE: {
            const auto evAct = tools3000::service::volume_policy::classifyDeviceEvent(static_cast<DWORD>(wParam));
            if (evAct == tools3000::service::volume_policy::DeviceRemovalAction::ReleaseHandleForQueryRemove ||
                evAct == tools3000::service::volume_policy::DeviceRemovalAction::RestoreAfterQueryRemoveFailed ||
                evAct == tools3000::service::volume_policy::DeviceRemovalAction::UnloadRemovedVolume) {
                handleVolumeDeviceEvent(static_cast<DWORD>(wParam), reinterpret_cast<LPVOID>(lParam));
            }
            if (wParam == DBT_DEVICEARRIVAL ||
                wParam == DBT_DEVICEREMOVECOMPLETE ||
                wParam == DBT_DEVNODES_CHANGED) {
                SetTimer(hwnd, kDebounceTimerId, 250, nullptr);
            }
            return TRUE;
        }
        case WM_TIMER:
            if (wParam == kDebounceTimerId) {
                KillTimer(hwnd, kDebounceTimerId);
                handleDeviceHotplugChange();
                return 0;
            }
            break;
        case WM_CLOSE:
            KillTimer(hwnd, kDebounceTimerId);
            DestroyWindow(hwnd);
            return 0;
        case WM_DESTROY:
            PostQuitMessage(0);
            return 0;
        default:
            break;
    }
    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

void DeviceHotplugWatcherThread() {
    try {
    const HINSTANCE hInst = GetModuleHandleW(nullptr);
    constexpr const wchar_t* kClassName = L"Tools3000_ServiceHotplugSink";

    WNDCLASSEXW wc{};
    wc.cbSize = sizeof(wc);
    wc.lpfnWndProc = HotplugSinkWndProc;
    wc.hInstance = hInst;
    wc.lpszClassName = kClassName;
    RegisterClassExW(&wc);

    HWND hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        kClassName,
        L"",
        WS_POPUP,
        0, 0, 0, 0,
        nullptr,
        nullptr,
        hInst,
        nullptr);
    if (!hwnd) {
        return;
    }

    g_HotplugWindow.store(hwnd, std::memory_order_release);
    if (!g_IsRunning.load(std::memory_order_acquire)) {
        g_HotplugWindow.store(nullptr, std::memory_order_release);
        DestroyWindow(hwnd);
        return;
    }
    if (!g_RunningAsWindowsService.load(std::memory_order_acquire)) {
        for (const auto& p : snapshotParsers()) {
            registerVolumeDeviceNotify(p);
        }
    }

    MSG msg{};
    while (GetMessageW(&msg, nullptr, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    g_HotplugWindow.store(nullptr, std::memory_order_release);
    } catch (const std::exception& e) {
        g_HotplugWindow.store(nullptr, std::memory_order_release);
        spdlog::error("DeviceHotplugWatcherThread terminated on exception: {}", e.what());
    } catch (...) {
        g_HotplugWindow.store(nullptr, std::memory_order_release);
        spdlog::error("DeviceHotplugWatcherThread terminated on unknown exception");
    }
}

void stopBackgroundJobs() {
    g_AcceptBackgroundJobs.store(false, std::memory_order_release);
    g_DynamicWorkers.setAccepting(false);
    invalidateContentPlanCache(
        tools3000::service::content::ContentPlanInvalidationReason::ServiceShutdown);
    for (auto& parser : snapshotParsers()) {
        if (parser) parser->requestStop();
    }

    std::jthread rebuild;
    std::jthread snapshot;
    std::jthread pipePoke;
    {
        std::lock_guard lock(g_BackgroundJobMutex);
        if (g_RebuildJob.joinable()) g_RebuildJob.request_stop();
        if (g_SnapshotJob.joinable()) g_SnapshotJob.request_stop();
        if (g_PipePokeJob.joinable()) g_PipePokeJob.request_stop();
        rebuild = std::move(g_RebuildJob);
        snapshot = std::move(g_SnapshotJob);
        pipePoke = std::move(g_PipePokeJob);
    }
    try {
        if (pipePoke.joinable()) pipePoke.join();
    } catch (...) {
    }
    try {
        if (rebuild.joinable()) rebuild.join();
    } catch (...) {
    }
    try {
        if (snapshot.joinable()) snapshot.join();
    } catch (...) {
    }
    g_DynamicWorkers.shutdownAndJoinAll();
}

struct ScopedBackgroundIoMode {
    bool active = false;
    int prevPriority = THREAD_PRIORITY_NORMAL;
    bool cpuLowered = false;
    /// enableBackgroundIo=true：机械盘路径，进入 THREAD_MODE_BACKGROUND_BEGIN（CPU + I/O + 内存页优先级全降）；
    /// enableBackgroundIo=false：SSD 路径，仅将 CPU 优先级降为 BELOW_NORMAL，磁盘 I/O 保持正常优先级满血扫描。
    explicit ScopedBackgroundIoMode(bool enableBackgroundIo = true) noexcept {
        HANDLE hThread = GetCurrentThread();
        if (enableBackgroundIo) {
            active = (SetThreadPriority(hThread, THREAD_MODE_BACKGROUND_BEGIN) != FALSE);
        }
        if (!active) {
            prevPriority = GetThreadPriority(hThread);
            cpuLowered = (SetThreadPriority(hThread, THREAD_PRIORITY_BELOW_NORMAL) != FALSE);
        }
    }
    ~ScopedBackgroundIoMode() noexcept {
        if (active) {
            SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_END);
        } else if (cpuLowered && prevPriority != THREAD_PRIORITY_ERROR_RETURN) {
            SetThreadPriority(GetCurrentThread(), prevPriority);
        }
    }
    ScopedBackgroundIoMode(const ScopedBackgroundIoMode&) = delete;
    ScopedBackgroundIoMode& operator=(const ScopedBackgroundIoMode&) = delete;
};

bool isSystemOrDbOnRotationalHdd() {
    static std::once_flag s_once;
    static bool s_onHdd = false;
    try {
        std::call_once(s_once, []() {
            wchar_t winDir[MAX_PATH]{};
            char sysDrive = 'C';
            if (GetSystemWindowsDirectoryW(winDir, MAX_PATH) >= 2 && winDir[1] == L':' && winDir[0] <= 0x7F) {
                sysDrive = static_cast<char>(std::toupper(static_cast<unsigned char>(winDir[0])));
            }
            char dbDrive = sysDrive;
            const std::wstring dbPath = tools3000::service::db::DatabaseManager::instance().getDbPath();
            if (dbPath.size() >= 2 && dbPath[1] == L':' && dbPath[0] <= 0x7F) {
                dbDrive = static_cast<char>(std::toupper(static_cast<unsigned char>(dbPath[0])));
            }
            const bool sysHdd = MftParser::isDriveRotationalDisk(sysDrive);
            const bool dbHdd = (dbDrive == sysDrive) ? sysHdd : MftParser::isDriveRotationalDisk(dbDrive);
            s_onHdd = sysHdd || dbHdd;
            spdlog::info(
                "Service paging/db storage media detected (systemDrive={}:, dbDrive={}:, rotationalHdd={})",
                sysDrive,
                dbDrive,
                s_onHdd ? "true" : "false");
        });
    } catch (...) {
        return false;
    }
    return s_onHdd;
}

std::atomic<uint64_t> g_LastAutoCompactSnapshotTick{0};
std::atomic<uint64_t> g_LastSnapshotSavedTick{0};
std::atomic<uint64_t> g_LastFullCompactTick{0};

void PerformGentlePostWorkTrim(const char* reason) {
    const auto mode = static_cast<ServiceMemoryMode>(g_MemoryMode.load(std::memory_order_acquire));
    if (mode == ServiceMemoryMode::FullResident) {
        return;
    }

    std::unique_lock<std::mutex> trimLock(g_MemoryTrimMutex, std::try_to_lock);
    if (!trimLock.owns_lock()) {
        return;
    }

    const uint64_t startEpoch = g_ActivityEpoch.load(std::memory_order_acquire);
    const auto shouldYield = [&]() noexcept {
        return !tools3000::service::lifecycle::shouldContinueCooperativeTrim(
            tools3000::service::lifecycle::CooperativeTrimCheckpointInput{
                .isManualTrim = false,
                .serviceRunning = g_IsRunning.load(std::memory_order_acquire),
                .inFlightUserQueries = g_InFlightUserQueries.load(std::memory_order_acquire),
                .rebuildInProgress = g_RebuildInProgress.load(std::memory_order_acquire),
                .snapshotInProgress = false,
                .initialIndexWorkers = g_InitialIndexWorkers.load(std::memory_order_acquire),
                .dynamicIndexWorkers = g_DynamicIndexWorkers.load(std::memory_order_acquire),
                .startActivityEpoch = startEpoch,
                .currentActivityEpoch = g_ActivityEpoch.load(std::memory_order_acquire),
            });
    };
    if (shouldYield()) {
        return;
    }

    uint64_t beforeWs = 0;
    uint64_t beforePriv = 0;
    querySelfMemoryUsage(beforeWs, beforePriv);

    const auto parsers = snapshotParsers();
    for (const auto& parser : parsers) {
        if (shouldYield()) {
            spdlog::debug("Yielded post-{} memory compact before parser shrink due to user activity",
                          reason ? reason : "work");
            return;
        }
        if (!parser) continue;
        parser->shrinkIndexCapacity();
    }

    if (shouldYield()) {
        return;
    }
    HeapCompact(GetProcessHeap(), 0);
    const ParserMemoryBreakdown breakdown = collectParserMemoryBreakdown(parsers);
    uint64_t midWs = 0;
    uint64_t midPriv = 0;
    querySelfMemoryUsage(midWs, midPriv);
    const bool pagefileOrDbOnHdd = isSystemOrDbOnRotationalHdd();
    const bool evictWs =
        tools3000::service::ServiceStoragePolicy::shouldEvictWorkingSetToPagefile(
            pagefileOrDbOnHdd, false, breakdown.allPopulatedVolumesMapped, midPriv);
    if (evictWs && !shouldYield()) {
        SetProcessWorkingSetSizeEx(GetCurrentProcess(), static_cast<SIZE_T>(-1), static_cast<SIZE_T>(-1), 0);
    }

    uint64_t afterWs = 0;
    uint64_t afterPriv = 0;
    querySelfMemoryUsage(afterWs, afterPriv);
    spdlog::info(
        "Service post-{} memory compact completed: workingSet {} MB -> {} MB, private {} MB (mapped={} MB, deltaRecs={}, allMapped={}, evictedWs={})",
        reason ? reason : "work",
        beforeWs / (1024ULL * 1024ULL),
        afterWs / (1024ULL * 1024ULL),
        afterPriv / (1024ULL * 1024ULL),
        breakdown.totalMappedBaselineBytes / (1024ULL * 1024ULL),
        breakdown.totalDeltaRecords,
        breakdown.allPopulatedVolumesMapped ? "true" : "false",
        evictWs ? "true" : "false");
}

void scheduleSnapshot(std::vector<std::shared_ptr<MftParser>> parsers, std::string_view reason) {
    if (!g_AcceptBackgroundJobs.load(std::memory_order_acquire) || parsers.empty()) return;
    std::lock_guard lock(g_BackgroundJobMutex);
    if (g_SnapshotInProgress.exchange(true, std::memory_order_acq_rel)) return;
    if (g_SnapshotJob.joinable()) g_SnapshotJob.join();

    g_SnapshotJob = std::jthread(
        [parsers = std::move(parsers), reason = std::string(reason)](std::stop_token stop) {
            ScopedBackgroundIoMode bgIo;
            // 若单个慢机械盘扫描超过 30 秒，先为已完成的 SSD 卷落盘一次子集快照，防止中途断电/关机白扫；
            // 待全部卷完成后再补写完整快照。
            constexpr uint64_t kPartialSubsetSnapshotDelayMs = 30ULL * 1000ULL;
            const uint64_t waitStartTick = GetTickCount64();
            bool partialSubsetSaved = false;
            while (!stop.stop_requested() &&
                   (g_InitialIndexWorkers.load(std::memory_order_acquire) > 0 ||
                    g_DynamicIndexWorkers.load(std::memory_order_acquire) > 0)) {
                if (!partialSubsetSaved && (GetTickCount64() - waitStartTick) >= kPartialSubsetSnapshotDelayMs) {
                    const auto rawParsers = toRawParserPointers(parsers);
                    bool anyReady = false;
                    for (auto* p : rawParsers) {
                        if (p && p->isInitialScanDone()) {
                            anyReady = true;
                            break;
                        }
                    }
                    if (anyReady) {
                        partialSubsetSaved = true;
                        try {
                            for (auto* p : rawParsers) {
                                if (p && p->isInitialScanDone()) p->flushPendingUsnChanges();
                            }
                            if (tools3000::service::db::DatabaseManager::instance().saveSnapshot(rawParsers)) {
                                recordPersistedUsns(rawParsers);
                                g_LastSnapshotSavedTick.store(GetTickCount64(), std::memory_order_release);
                                spdlog::info("{} partial volume subset snapshot saved while remaining volumes continue scanning",
                                             reason);
                            }
                        } catch (const std::exception& e) {
                            spdlog::warn("{} partial volume subset snapshot failed: {}", reason, e.what());
                        } catch (...) {
                            spdlog::warn("{} partial volume subset snapshot failed with unknown exception", reason);
                        }
                    }
                }
                std::this_thread::sleep_for(std::chrono::milliseconds(50));
            }
            try {
                if (!stop.stop_requested()) {
                    const auto liveOwners = snapshotParsers();
                    const auto rawParsers = toRawParserPointers(liveOwners);
                    for (auto* p : rawParsers) {
                        if (p && p->isReadyForQuery()) p->flushPendingUsnChanges();
                    }
                    const bool ok = tools3000::service::db::DatabaseManager::instance().saveSnapshot(rawParsers);
                    if (ok) {
                        const uint64_t savedTick = GetTickCount64();
                        recordPersistedUsns(rawParsers);
                        g_LastSnapshotSavedTick.store(savedTick, std::memory_order_release);
                        g_LastFullCompactTick.store(savedTick, std::memory_order_release);
                    }
                    spdlog::info("{} database snapshot {}", reason, ok ? "saved" : "failed");
                }
            } catch (const std::exception& e) {
                spdlog::error("{} database snapshot failed: {}", reason, e.what());
            } catch (...) {
                spdlog::error("{} database snapshot failed with unknown exception", reason);
            }
            g_SnapshotInProgress.store(false, std::memory_order_release);
            if (!stop.stop_requested()) {
                PerformGentlePostWorkTrim("snapshot");
            }
        });
}

void scheduleDeltaSidecar(std::vector<std::shared_ptr<MftParser>> parsers, std::string_view reason) {
    if (!g_AcceptBackgroundJobs.load(std::memory_order_acquire) || parsers.empty()) return;
    std::lock_guard lock(g_BackgroundJobMutex);
    if (g_SnapshotInProgress.exchange(true, std::memory_order_acq_rel)) return;
    if (g_SnapshotJob.joinable()) g_SnapshotJob.join();

    g_SnapshotJob = std::jthread(
        [parsers = std::move(parsers), reason = std::string(reason)](std::stop_token stop) {
            ScopedBackgroundIoMode bgIo;
            try {
                if (!stop.stop_requested()) {
                    const auto liveOwners = snapshotParsers();
                    const auto rawParsers = toRawParserPointers(liveOwners);
                    for (auto* p : rawParsers) {
                        if (p && p->isReadyForQuery()) p->flushPendingUsnChanges();
                    }
                    uint64_t writtenBytes = 0;
                    const bool ok = tools3000::service::db::DatabaseManager::instance().saveDeltaSidecar(
                        rawParsers, &writtenBytes);
                    if (ok) {
                        recordPersistedUsns(rawParsers);
                        g_LastSnapshotSavedTick.store(GetTickCount64(), std::memory_order_release);
                        spdlog::info("{} delta sidecar saved ({} KB)", reason, (writtenBytes + 1023ULL) / 1024ULL);
                    } else {
                        spdlog::warn("{} delta sidecar skipped/failed", reason);
                    }
                }
            } catch (const std::exception& e) {
                spdlog::error("{} delta sidecar failed: {}", reason, e.what());
            } catch (...) {
                spdlog::error("{} delta sidecar failed with unknown exception", reason);
            }
            g_SnapshotInProgress.store(false, std::memory_order_release);
        });
}

bool scheduleRebuild() {
    if (!g_IsRunning.load(std::memory_order_acquire) ||
        !g_AcceptBackgroundJobs.load(std::memory_order_acquire) ||
        g_InitialIndexWorkers.load(std::memory_order_acquire) > 0) return false;

    std::lock_guard lock(g_BackgroundJobMutex);
    if (g_RebuildInProgress.exchange(true, std::memory_order_acq_rel)) return false;
    if (g_RebuildJob.joinable()) g_RebuildJob.join();

    invalidateContentPlanCache(
        tools3000::service::content::ContentPlanInvalidationReason::VolumeRebuild);
    tools3000::service::launcher::AppsFolderCatalog::instance().invalidate();
    pruneRemovedVolumes();
    auto parsers = snapshotParsers();
    for (auto& parser : parsers) {
        if (parser) parser->resetStopRequest();
    }
    g_RebuildJob = std::jthread([parsers = std::move(parsers)](std::stop_token stop) {
        struct RebuildFlagReset {
            ~RebuildFlagReset() noexcept {
                g_RebuildInProgress.store(false, std::memory_order_release);
            }
        } rebuildResetGuard;
        try {
            for (const auto& parser : parsers) {
                if (parser) parser->StopListening();
            }
            const auto diskGroups = groupVolumesByPhysicalDisk(parsers);
            tools3000::service::lifecycle::ScopedThreadVectorGuard workers(diskGroups.size());
            for (const auto& group : diskGroups) {
                workers.emplace_back([group, stop]() noexcept {
                    try {
                        ScopedBackgroundIoMode bgIo(
                            tools3000::service::ServiceStoragePolicy::shouldUseBackgroundIoForVolumeScan(
                                groupContainsRotationalDisk(group)));
                        for (const auto& parser : group) {
                            if (!parser || stop.stop_requested()) break;
                            try {
                                parser->EnumerateFiles();
                                if (!stop.stop_requested()) parser->StartListening();
                            } catch (const std::exception& e) {
                                spdlog::error("Rebuild failed on drive {}: {}", parser->getDriveLetter(), e.what());
                            } catch (...) {
                                spdlog::error("Rebuild failed on drive {} with unknown exception", parser->getDriveLetter());
                            }
                        }
                    } catch (...) {
                    }
                });
            }
            workers.joinAll();
            invalidateContentPlanCache(
                tools3000::service::content::ContentPlanInvalidationReason::VolumeRebuild);
            try {
                if (!stop.stop_requested()) {
                    ScopedBackgroundIoMode bgIo;
                    const auto rawParsers = toRawParserPointers(parsers);
                    const bool anyRebuildFailed = std::any_of(rawParsers.begin(), rawParsers.end(),
                        [](const MftParser* p) { return p && p->lastEnumerateFailed(); });
                    if (anyRebuildFailed) {
                        spdlog::warn("Rebuild snapshot skipped: one or more volumes failed enumeration; preserving existing healthy snapshot");
                    } else if (tools3000::service::db::DatabaseManager::instance().saveSnapshot(rawParsers)) {
                        const uint64_t savedTick = GetTickCount64();
                        recordPersistedUsns(rawParsers);
                        g_LastSnapshotSavedTick.store(savedTick, std::memory_order_release);
                        g_LastFullCompactTick.store(savedTick, std::memory_order_release);
                    }
                }
            } catch (const std::exception& e) {
                spdlog::error("Rebuild snapshot failed: {}", e.what());
            } catch (...) {
                spdlog::error("Rebuild snapshot failed with unknown exception");
            }
            g_RebuildInProgress.store(false, std::memory_order_release);
            if (!stop.stop_requested()) {
                PerformGentlePostWorkTrim("rebuild");
            }
        } catch (const std::exception& e) {
            spdlog::error("Rebuild background job failed: {}", e.what());
        } catch (...) {
            spdlog::error("Rebuild background job failed with unknown exception");
        }
    });
    return true;
}

// 主程序退出时会通过管道请求停机。工作线程此刻大多阻塞在 ConnectNamedPipe 上，
// 单靠清掉运行标志叫不醒它们，还得真的连上来几次。这件事必须交给另一个线程，
// 否则正在处理停机请求的那个线程会连到自己身上。
void RequestServiceShutdown() {
    if (!g_IsRunning.exchange(false)) return;
    g_QueryConcurrencyGate.notifyAll();
    if (g_ServiceStopEvent != INVALID_HANDLE_VALUE) SetEvent(g_ServiceStopEvent);
    if (HWND hotplugHwnd = g_HotplugWindow.exchange(nullptr, std::memory_order_acq_rel)) {
        PostMessageW(hotplugHwnd, WM_CLOSE, 0, 0);
    }

    try {
        std::string mainPipeCopy = g_SearchPipeName;
        std::string compatPipeCopy = g_CompatTokenPipeName;
        std::jthread prevPoke;
        {
            std::lock_guard<std::mutex> lock(g_BackgroundJobMutex);
            prevPoke = std::move(g_PipePokeJob);
            g_PipePokeJob = std::jthread([mainPipeCopy = std::move(mainPipeCopy),
                                          compatPipeCopy = std::move(compatPipeCopy)](std::stop_token stop) noexcept {
                try {
                    const auto deadline = std::chrono::steady_clock::now() + std::chrono::seconds(3);
                    const auto pokePipe = [](const std::string& name) noexcept -> bool {
                        if (name.empty()) return false;
                        const std::wstring wideName(name.begin(), name.end());
                        HANDLE poke = CreateFileW(wideName.c_str(), GENERIC_READ | GENERIC_WRITE, 0,
                                                  nullptr, OPEN_EXISTING, 0, nullptr);
                        if (poke == INVALID_HANDLE_VALUE) {
                            return GetLastError() != ERROR_FILE_NOT_FOUND;
                        }
                        CloseHandle(poke);
                        return true;
                    };
                    while (!stop.stop_requested() && std::chrono::steady_clock::now() < deadline) {
                        const bool mainAlive = pokePipe(mainPipeCopy);
                        const bool compatAlive = pokePipe(compatPipeCopy);
                        if (!mainAlive && !compatAlive) {
                            break;
                        }
                        std::this_thread::sleep_for(std::chrono::milliseconds(10));
                    }
                } catch (...) {
                }
            });
        }
        if (prevPoke.joinable()) {
            prevPoke.request_stop();
            prevPoke.join();
        }
    } catch (...) {
    }
}

bool PerformServiceMemoryTrim(uint64_t* outBeforeWs = nullptr,
                              uint64_t* outAfterWs = nullptr,
                              bool isManualTrim = false) {
    namespace lc = tools3000::service::lifecycle;
    std::lock_guard<std::mutex> trimLock(g_MemoryTrimMutex);

    const uint64_t startEpoch = g_ActivityEpoch.load(std::memory_order_acquire);
    const uint64_t trimThresholdMs =
        static_cast<uint64_t>(g_IdleTrimMinutes.load(std::memory_order_acquire)) * 60000ULL;
    const auto buildEligibility = [&]() noexcept {
        return lc::IdleTrimEligibilityInput{
            .isManualTrim = isManualTrim,
            .serviceRunning = g_IsRunning.load(std::memory_order_acquire),
            .searchIndexReady = g_SearchIndexReady.load(std::memory_order_acquire),
            .isFullResidentMode =
                static_cast<ServiceMemoryMode>(g_MemoryMode.load(std::memory_order_acquire)) ==
                ServiceMemoryMode::FullResident,
            .inFlightUserQueries = g_InFlightUserQueries.load(std::memory_order_acquire),
            .rebuildInProgress = g_RebuildInProgress.load(std::memory_order_acquire),
            .snapshotInProgress = g_SnapshotInProgress.load(std::memory_order_acquire),
            .initialIndexWorkers = g_InitialIndexWorkers.load(std::memory_order_acquire),
            .dynamicIndexWorkers = g_DynamicIndexWorkers.load(std::memory_order_acquire),
            .nowTickMs = GetTickCount64(),
            .lastUserActivityTickMs = g_LastUserActivityTick.load(std::memory_order_acquire),
            .trimThresholdMs = trimThresholdMs,
        };
    };
    const auto checkCooperativeYield = [&]() noexcept {
        return lc::evaluateCooperativeTrimYield(lc::CooperativeTrimCheckpointInput{
            .isManualTrim = isManualTrim,
            .serviceRunning = g_IsRunning.load(std::memory_order_acquire),
            .inFlightUserQueries = g_InFlightUserQueries.load(std::memory_order_acquire),
            .rebuildInProgress = g_RebuildInProgress.load(std::memory_order_acquire),
            .snapshotInProgress = g_SnapshotInProgress.load(std::memory_order_acquire),
            .initialIndexWorkers = g_InitialIndexWorkers.load(std::memory_order_acquire),
            .dynamicIndexWorkers = g_DynamicIndexWorkers.load(std::memory_order_acquire),
            .startActivityEpoch = startEpoch,
            .currentActivityEpoch = g_ActivityEpoch.load(std::memory_order_acquire),
        });
    };

    uint64_t beforeWs = 0;
    uint64_t beforePriv = 0;
    querySelfMemoryUsage(beforeWs, beforePriv);
    if (outBeforeWs) *outBeforeWs = beforeWs;

    // 锁内权威二次原子重检（彻底消除 Watchdog TOCTOU 竞态）
    if (const auto entryAbort = lc::evaluateIdleTrimEligibility(buildEligibility());
        entryAbort != lc::IdleTrimAbortReason::Allowed) {
        if (outAfterWs) *outAfterWs = beforeWs;
        spdlog::debug("Aborted automatic cold memory trim at lock entry (reason={})",
                      lc::idleTrimAbortReasonToString(entryAbort));
        return false;
    }

    clearAllContentCachesForTrim(/*clearSlowFileBreaker=*/isManualTrim);
    if (isManualTrim) {
        tools3000::service::viewport::ViewportSessionStore::instance().clearAll();
    } else {
        // 自动后台修剪仅释放闲置 >= 30s 的视口会话，绝不在用户正在翻阅文档/图片/全盘列表时抽走活跃会话
        constexpr uint64_t kViewportIdleTrimGuardMs = 30000ULL;
        (void)tools3000::service::viewport::ViewportSessionStore::instance().clearIfIdle(kViewportIdleTrimGuardMs);
    }
    tools3000::service::content::ContentTextCache::instance().clear();
    tools3000::service::launcher::AppsFolderCatalog::instance().invalidate();

    // 保持所有卷的 USN 实时监听线程 100% 存活，绝不遗漏任何文件变更；
    // 逐卷拿写锁前执行合作式让权检查，一旦用户呼出搜索立即让权绝不阻塞前台查询。
    const auto parsers = snapshotParsers();
    for (const auto& parser : parsers) {
        if (const auto yieldReason = checkCooperativeYield();
            yieldReason != lc::IdleTrimAbortReason::Allowed) {
            uint64_t curWs = 0;
            uint64_t curPriv = 0;
            querySelfMemoryUsage(curWs, curPriv);
            if (outAfterWs) *outAfterWs = curWs;
            spdlog::info("Cooperatively yielded cold memory trim before parser shrink (reason={})",
                         lc::idleTrimAbortReasonToString(yieldReason));
            return false;
        }
        if (!parser) continue;
        parser->flushPendingUsnChanges();
        parser->releaseQueryCaches();
        parser->shrinkIndexCapacity();
    }

    // 驱逐工作集前的最终合作式让权检查点（绝不在用户刚换回热页后又抽干工作集！）
    if (const auto preEvictAbort = checkCooperativeYield();
        preEvictAbort != lc::IdleTrimAbortReason::Allowed ||
        (!isManualTrim && lc::evaluateIdleTrimEligibility(buildEligibility()) != lc::IdleTrimAbortReason::Allowed)) {
        uint64_t curWs = 0;
        uint64_t curPriv = 0;
        querySelfMemoryUsage(curWs, curPriv);
        if (outAfterWs) *outAfterWs = curWs;
        spdlog::info("Cooperatively yielded cold memory trim before working-set eviction (reason={})",
                     lc::idleTrimAbortReasonToString(preEvictAbort));
        return false;
    }

    HeapCompact(GetProcessHeap(), 0);
    const ParserMemoryBreakdown breakdown = collectParserMemoryBreakdown(parsers);
    uint64_t midWs = 0;
    uint64_t midPriv = 0;
    querySelfMemoryUsage(midWs, midPriv);
    const bool pagefileOrDbOnHdd = isSystemOrDbOnRotationalHdd();
    const bool evictWs =
        tools3000::service::ServiceStoragePolicy::shouldEvictWorkingSetToPagefile(
            pagefileOrDbOnHdd, isManualTrim, breakdown.allPopulatedVolumesMapped, midPriv);
    if (evictWs) {
        if (!isManualTrim && checkCooperativeYield() != lc::IdleTrimAbortReason::Allowed) {
            if (outAfterWs) *outAfterWs = midWs;
            spdlog::info("Cooperatively yielded working-set eviction right before SetProcessWorkingSetSizeEx");
            return false;
        }
        SetProcessWorkingSetSizeEx(GetCurrentProcess(), static_cast<SIZE_T>(-1), static_cast<SIZE_T>(-1), 0);
    }

    uint64_t afterWs = 0;
    uint64_t afterPriv = 0;
    querySelfMemoryUsage(afterWs, afterPriv);
    if (outAfterWs) *outAfterWs = afterWs;

    g_LastTrimmedAtMs.store(currentEpochMillis(), std::memory_order_release);
    g_LastTrimMonotonicTick.store(GetTickCount64(), std::memory_order_release);
    if (checkCooperativeYield() == lc::IdleTrimAbortReason::Allowed &&
        g_InFlightUserQueries.load(std::memory_order_acquire) == 0) {
        g_TrimmedDuringIdle.store(true, std::memory_order_release);
        for (const auto& parser : parsers) {
            if (parser) {
                parser->setColdUsnBatchingEnabled(true);
            }
        }
    }
    spdlog::info(
        "Service cold memory trim completed: workingSet {} MB -> {} MB, private {} MB (mapped={} MB, deltaRecs={}, allMapped={}, manual={}, evictedWs={})",
        beforeWs / (1024ULL * 1024ULL),
        afterWs / (1024ULL * 1024ULL),
        afterPriv / (1024ULL * 1024ULL),
        breakdown.totalMappedBaselineBytes / (1024ULL * 1024ULL),
        breakdown.totalDeltaRecords,
        breakdown.allPopulatedVolumesMapped ? "true" : "false",
        isManualTrim ? "true" : "false",
        evictWs ? "true" : "false");
    return true;
}

void flushHistoryAndSaveSnapshotIfNeeded(bool forceSave) {
    if (!forceSave && g_ShutdownSnapshotFlushed.exchange(true, std::memory_order_acq_rel)) {
        return;
    }
    if (forceSave) {
        g_ShutdownSnapshotFlushed.store(true, std::memory_order_release);
    }
    try {
        tools3000::service::db::RunHistoryManager::instance().flush();
        tools3000::service::db::SearchHistoryManager::instance().save();
    } catch (...) {
    }

    const auto owners = snapshotParsers();
    const auto rawParsers = toRawParserPointers(owners);
    if (rawParsers.empty()) return;

    for (auto* p : rawParsers) {
        if (p) {
            p->setColdUsnBatchingEnabled(false);
            p->flushPendingUsnChanges();
        }
    }

    const ParserMemoryBreakdown breakdown = collectParserMemoryBreakdown(owners);
    const PersistenceDeltaMetrics metrics = computePersistenceDeltaMetrics(rawParsers, /*probeJournalWrapBounds=*/false);
    const auto dbStats = tools3000::service::db::DatabaseManager::instance().getStats();
    const uint64_t sidecarBytes = tools3000::service::db::DatabaseManager::instance().getDeltaSidecarSizeBytes();
    const auto action = tools3000::service::decideShutdownPersistence(
        forceSave, breakdown.allPopulatedVolumesMapped, breakdown.anyUnmappedPopulatedVolume,
        breakdown.totalDeltaRecords, breakdown.totalPrivateIndexBytes, metrics, dbStats, sidecarBytes);
    if (action == tools3000::service::ServiceStoragePolicy::SnapshotPersistenceAction::SaveDeltaSidecar) {
        try {
            uint64_t writtenBytes = 0;
            const bool saved = tools3000::service::db::DatabaseManager::instance().saveDeltaSidecar(
                rawParsers, &writtenBytes);
            if (saved) {
                recordPersistedUsns(rawParsers);
                g_LastSnapshotSavedTick.store(GetTickCount64(), std::memory_order_release);
                spdlog::info("Pre-shutdown incremental delta sidecar saved ({} KB)", (writtenBytes + 1023ULL) / 1024ULL);
                return;
            }
            spdlog::warn("Pre-shutdown delta sidecar failed; falling back to full snapshot save");
        } catch (const std::exception& e) {
            spdlog::warn("Pre-shutdown delta sidecar threw ({}); falling back to full snapshot save", e.what());
        } catch (...) {
            spdlog::warn("Pre-shutdown delta sidecar threw unknown exception; falling back to full snapshot save");
        }
    }

    if (action != tools3000::service::ServiceStoragePolicy::SnapshotPersistenceAction::None) {
        try {
            const bool saved = tools3000::service::db::DatabaseManager::instance().saveSnapshot(rawParsers);
            if (saved) {
                const uint64_t savedTick = GetTickCount64();
                recordPersistedUsns(rawParsers);
                g_LastSnapshotSavedTick.store(savedTick, std::memory_order_release);
                g_LastFullCompactTick.store(savedTick, std::memory_order_release);
            }
            spdlog::info("Pre-shutdown full database snapshot {}", saved ? "saved" : "skipped/failed");
        } catch (const std::exception& e) {
            spdlog::error("Pre-shutdown snapshot failed: {}", e.what());
        } catch (...) {
            spdlog::error("Pre-shutdown snapshot failed with unknown exception");
        }
    }
}

void MemoryPolicyWatchdogThread() {
    spdlog::info("Memory policy watchdog thread started.");
    try {
    while (g_IsRunning.load(std::memory_order_acquire)) {
        try {
        const DWORD waitRes = (g_ServiceStopEvent != INVALID_HANDLE_VALUE && g_ServiceStopEvent != nullptr)
            ? WaitForSingleObject(g_ServiceStopEvent, 15000)
            : WAIT_TIMEOUT;
        if (waitRes == WAIT_OBJECT_0 || !g_IsRunning.load(std::memory_order_acquire)) {
            break;
        }
        if (g_ServiceStopEvent == INVALID_HANDLE_VALUE || g_ServiceStopEvent == nullptr) {
            std::this_thread::sleep_for(std::chrono::seconds(15));
            if (!g_IsRunning.load(std::memory_order_acquire)) break;
        }

        g_DynamicWorkers.reapFinished();

        if (!g_SearchIndexReady.load(std::memory_order_acquire) ||
            g_InFlightUserQueries.load(std::memory_order_acquire) > 0 ||
            g_RebuildInProgress.load(std::memory_order_acquire) ||
            g_SnapshotInProgress.load(std::memory_order_acquire) ||
            g_InitialIndexWorkers.load(std::memory_order_acquire) > 0 ||
            g_DynamicIndexWorkers.load(std::memory_order_acquire) > 0) {
            continue;
        }

        const uint64_t nowTick = GetTickCount64();
        const uint64_t lastTick = g_LastUserActivityTick.load(std::memory_order_acquire);
        const uint64_t idleMs = (lastTick > 0 && nowTick > lastTick) ? (nowTick - lastTick) : 0ULL;

        constexpr uint64_t kPersistenceCheckCooldownMs = 60ULL * 1000ULL;
        constexpr uint64_t kPeriodicUsnCheckpointIdleGuardMs = 60ULL * 1000ULL;
        const uint64_t lastCheckTick = g_LastAutoCompactSnapshotTick.load(std::memory_order_acquire);
        if (idleMs >= kPeriodicUsnCheckpointIdleGuardMs &&
            (lastCheckTick == 0 || (nowTick >= lastCheckTick && (nowTick - lastCheckTick) >= kPersistenceCheckCooldownMs))) {
            g_LastAutoCompactSnapshotTick.store(nowTick, std::memory_order_release);
            const auto parsers = snapshotParsers();
            const auto rawParsers = toRawParserPointers(parsers);
            const ParserMemoryBreakdown breakdown = collectParserMemoryBreakdown(parsers);
            const PersistenceDeltaMetrics metrics = computePersistenceDeltaMetrics(rawParsers, /*probeJournalWrapBounds=*/true);
            const auto dbStats = tools3000::service::db::DatabaseManager::instance().getStats();
            const uint64_t sidecarBytes = tools3000::service::db::DatabaseManager::instance().getDeltaSidecarSizeBytes();
            const auto action = tools3000::service::decidePeriodicPersistence(
                breakdown.allPopulatedVolumesMapped, breakdown.anyUnmappedPopulatedVolume,
                breakdown.totalDeltaRecords, breakdown.totalPrivateIndexBytes, metrics, dbStats, sidecarBytes,
                nowTick, g_LastSnapshotSavedTick.load(std::memory_order_acquire),
                g_LastFullCompactTick.load(std::memory_order_acquire));
            if (action == tools3000::service::ServiceStoragePolicy::SnapshotPersistenceAction::CompactFullSnapshot) {
                scheduleSnapshot(parsers, "Adaptive full compaction");
            } else if (action == tools3000::service::ServiceStoragePolicy::SnapshotPersistenceAction::SaveDeltaSidecar) {
                scheduleDeltaSidecar(parsers, tools3000::service::selectPeriodicDeltaReason(metrics));
            }
        }

        const auto mode = static_cast<ServiceMemoryMode>(g_MemoryMode.load(std::memory_order_acquire));
        if (mode == ServiceMemoryMode::FullResident) {
            continue;
        }

        const uint64_t trimThresholdMs = static_cast<uint64_t>(g_IdleTrimMinutes.load(std::memory_order_acquire)) * 60000ULL;
        const uint64_t stopThresholdMs = static_cast<uint64_t>(g_IdleStopMinutes.load(std::memory_order_acquire)) * 60000ULL;

        // 实时重采样时钟与活跃状态（绝不复用 60s 持久化检查前的过期 nowTick/idleMs）
        const auto sampleLiveIdleMs = [&]() noexcept -> uint64_t {
            return tools3000::service::lifecycle::computeElapsedIdleMs(
                GetTickCount64(),
                g_LastUserActivityTick.load(std::memory_order_acquire));
        };
        const auto hasNoActiveWorkNow = [&]() noexcept -> bool {
            return g_SearchIndexReady.load(std::memory_order_acquire) &&
                   g_InFlightUserQueries.load(std::memory_order_acquire) == 0 &&
                   !g_RebuildInProgress.load(std::memory_order_acquire) &&
                   !g_SnapshotInProgress.load(std::memory_order_acquire) &&
                   g_InitialIndexWorkers.load(std::memory_order_acquire) == 0 &&
                   g_DynamicIndexWorkers.load(std::memory_order_acquire) == 0;
        };

        // 闲置期高水位再修剪判定：首次达到闲置阈值立即修剪；若闲置期间被后台 USN 写盘活动
        // （如 Docker / Syncthing）再次将工作集顶回 >= 64 MiB，则按冷却间隔温和再修剪，
        // 避免常驻服务物理内存长时间飘在数百 MB 且保持 USN 监听 100% 存活。
        constexpr uint64_t kIdleRetrimWatermarkBytes = 64ULL * 1024ULL * 1024ULL;
        constexpr uint64_t kIdleRetrimMinCooldownMs = 120000ULL;
        const auto shouldRunIdleTrim = [&]() -> bool {
            if (!hasNoActiveWorkNow()) return false;
            const uint64_t liveNowTick = GetTickCount64();
            const uint64_t liveIdleMs = tools3000::service::lifecycle::computeElapsedIdleMs(
                liveNowTick, g_LastUserActivityTick.load(std::memory_order_acquire));
            if (liveIdleMs < trimThresholdMs) return false;
            if (!g_TrimmedDuringIdle.load(std::memory_order_acquire)) {
                return true;
            }
            const uint64_t lastTrimTick = g_LastTrimMonotonicTick.load(std::memory_order_acquire);
            const uint64_t sinceLastTrimMs = (lastTrimTick > 0 && liveNowTick >= lastTrimTick)
                ? (liveNowTick - lastTrimTick)
                : trimThresholdMs;
            const uint64_t retrimCooldownMs = (std::max)(trimThresholdMs, kIdleRetrimMinCooldownMs);
            if (sinceLastTrimMs < retrimCooldownMs) {
                return false;
            }
            uint64_t curWs = 0;
            uint64_t curPriv = 0;
            querySelfMemoryUsage(curWs, curPriv);
            return tools3000::service::ServiceStoragePolicy::shouldTriggerIdleRetrim(
                isSystemOrDbOnRotationalHdd(), curWs, kIdleRetrimWatermarkBytes);
        };

        if (mode == ServiceMemoryMode::IdleTrim) {
            if (shouldRunIdleTrim()) {
                PerformServiceMemoryTrim();
            }
        } else if (mode == ServiceMemoryMode::IdleStop) {
            const uint64_t liveIdleMs = sampleLiveIdleMs();
            if (hasNoActiveWorkNow() && liveIdleMs >= stopThresholdMs) {
                spdlog::info(
                    "Search service idle for {}s under idle_stop mode (threshold {}m); flushing snapshot and stopping.",
                    liveIdleMs / 1000ULL,
                    g_IdleStopMinutes.load(std::memory_order_acquire));
                flushHistoryAndSaveSnapshotIfNeeded(false);
                RequestServiceShutdown();
                break;
            }
            if (trimThresholdMs < stopThresholdMs && shouldRunIdleTrim()) {
                PerformServiceMemoryTrim();
            }
        }
        } catch (const std::exception& e) {
            spdlog::error("Memory policy watchdog iteration failed: {}", e.what());
        } catch (...) {
            spdlog::error("Memory policy watchdog iteration failed with unknown exception");
        }
    }
    } catch (const std::exception& e) {
        spdlog::error("Memory policy watchdog thread terminated on exception: {}", e.what());
    } catch (...) {
        spdlog::error("Memory policy watchdog thread terminated on unknown exception");
    }
    spdlog::info("Memory policy watchdog thread stopped.");
}

std::string WStringToString(const std::wstring& wstr) {
    return tools3000::service::runtime_support::wideToUtf8Bounded(wstr);
}

std::wstring StringToWString(const std::string& str) {
    return tools3000::service::runtime_support::utf8ToWideBounded(str);
}

void InitLogger() {
    tools3000::service::runtime_support::initServiceLogger();
}

// --------------------------------------------------------------------------------------
// Named Pipe Server
// --------------------------------------------------------------------------------------
#include <chrono>

nlohmann::json ProcessSearchQuery(
    const std::wstring& rawInput,
    const tools3000::service::pipe_auth::PipeClientAuthSession& authSession = {}
) {
    const HANDLE hClientToken = authSession.clientToken;
    const bool isSameUserProcessSid = authSession.isSameUserProcessSid;
    const std::wstring effectiveClientSid = !authSession.clientSid.empty()
        ? authSession.clientSid
        : g_SearchClientSid;

    std::wstring wQuery;
    std::string searchMode = "name";
    std::vector<char> enabledDrives;
    SearchExcludeOptions excludeOpts;
    SearchParseOptions parseOpts;
    size_t requestedLimit = 100;
    bool limitWasAutoZero = false;
    bool progressive = false;
    size_t requestCursor = 0;
    uint64_t requestedPlanId = 0;
    uint64_t queryId = 0;
    std::vector<std::pair<std::wstring, double>> dialogPriorities;
    std::optional<tools3000::service::content::ContentFormatFilter> requestFormatFilter;
    std::string formatSignaturePart;
    bool isExternalClient = false;

    std::string utf8Input = WStringToString(rawInput);
    tools3000::service::volume_policy::PartialQueryReadiness preReadiness{};
    {
        bool isAllowedDuringInit = false;
        std::vector<char> preRequestedDrives;
        if (!utf8Input.empty() && utf8Input.front() == '{') {
            try {
                const auto request = nlohmann::json::parse(utf8Input);
                const std::string action = request.value("action", "");
                isAllowedDuringInit =
                    (action == "shutdown" || action == "cancel" || action == "getDbStats" ||
                     action == "getMemoryStats" || action == "updateMemoryPolicy" ||
                     action == "updateIndexExcludeDrives" ||
                     action == "getIndexGeneration" || action == "closeViewport" ||
                     tools3000::service::folder_pipe::isFolderIndexPipeAction(action));
                if (request.contains("drives")) {
                    preRequestedDrives = tools3000::service::volume_policy::normalizeDriveJson(request["drives"]);
                } else if (request.contains("enabledDrives")) {
                    preRequestedDrives = tools3000::service::volume_policy::normalizeDriveJson(request["enabledDrives"]);
                }
            } catch (...) {
            }
        }
        preReadiness = evaluateCurrentQueryReadiness(preRequestedDrives);
        if (!isAllowedDuringInit && !preReadiness.allowQuery) {
            return {{"results", nlohmann::json::array()}, {"available", false},
                    {"initializing", true}, {"partialIndex", true},
                    {"indexingDrives", tools3000::service::volume_policy::drivesToJsonArray(preReadiness.indexingDrives)},
                    {"error", "search service initializing"}};
        }
    }
    if (!utf8Input.empty() && utf8Input.front() == '{') {
        try {
            auto reqJson = nlohmann::json::parse(utf8Input);
            if (reqJson.contains("clientSource") && reqJson["clientSource"].is_string()) {
                isExternalClient = tools3000::service::external_api::isExternalClientSource(
                    reqJson["clientSource"].get_ref<const std::string&>());
            }
            if (reqJson.contains("action") && reqJson["action"].is_string()) {
                std::string act = reqJson["action"].get<std::string>();
                if (isExternalClient && !tools3000::service::external_api::isActionAllowedForExternal(act)) {
                    return {{"success", false}, {"error", "read-only external API forbids mutating action: " + act}};
                }
                if (act == "cancel") {
                    tools3000::service::query::sharedEpochTracker().cancelAll();
                    g_QueryConcurrencyGate.notifyAll();
                    return {{"success", true}, {"cancelled", true}};
                }
                if (act == "getIndexGeneration") {
                    // 极轻量只读代次探测：不调用 markUserActivity()、不触碰主索引页，绝不干扰空闲内存休眠策略；
                    // 叠加冷态待合并 USN 队列计数，使调用方能实时感知后台变更而 0 工作集反弹。
                    const auto parsers = snapshotParsers();
                    uint64_t combinedGeneration = 0;
                    uint64_t totalMemRecords = 0;
                    for (const auto& p : parsers) {
                        if (!p) continue;
                        combinedGeneration += p->getIndexGeneration() + p->pendingUsnChangeCount();
                        totalMemRecords += p->getFileCount();
                    }
                    return {
                        {"success", true},
                        {"running", true},
                        {"ready", g_SearchIndexReady.load(std::memory_order_acquire) || evaluateCurrentQueryReadiness({}).allowQuery},
                        {"indexGeneration", combinedGeneration},
                        {"totalIndexedFiles", totalMemRecords}
                    };
                }
                if (act == "getMemoryStats") {
                    uint64_t wsBytes = 0;
                    uint64_t privBytes = 0;
                    querySelfMemoryUsage(wsBytes, privBytes);
                    const uint64_t nowTick = GetTickCount64();
                    const uint64_t lastTick = g_LastUserActivityTick.load(std::memory_order_acquire);
                    const uint64_t idleSeconds = (lastTick > 0 && nowTick > lastTick)
                        ? ((nowTick - lastTick) / 1000ULL)
                        : 0ULL;
                    const auto mode = static_cast<ServiceMemoryMode>(g_MemoryMode.load(std::memory_order_acquire));

                    namespace vp = tools3000::service::volume_policy;
                    const auto parsers = snapshotParsers();
                    const auto excludedKeys = g_IndexExcludeStore.getExcludedVolumeKeys();
                    auto volTelemetry = collectAggregatedVolumeTelemetry(
                        parsers, excludedKeys, g_SearchIndexReady.load(std::memory_order_acquire));
                    const bool isScm = g_RunningAsWindowsService.load(std::memory_order_acquire);
                    const bool isIndexingNow = !g_ParsersAssembled.load(std::memory_order_acquire) ||
                        g_InitialIndexWorkers.load(std::memory_order_acquire) > 0 ||
                        g_DynamicIndexWorkers.load(std::memory_order_acquire) > 0 ||
                        g_RebuildInProgress.load(std::memory_order_acquire) ||
                        (volTelemetry.indexedVolumes < volTelemetry.totalVolumes);
                    return {
                        {"success", true}, {"running", true}, {"indexing", isIndexingNow},
                        {"workingSetBytes", wsBytes}, {"privateBytes", privBytes},
                        {"memoryMode", serviceMemoryModeToString(mode)},
                        {"idleTrimMinutes", g_IdleTrimMinutes.load(std::memory_order_acquire)},
                        {"idleStopMinutes", g_IdleStopMinutes.load(std::memory_order_acquire)},
                        {"idleSeconds", idleSeconds},
                        {"lastTrimmedAt", g_LastTrimmedAtMs.load(std::memory_order_acquire)},
                        {"serviceRunMode", isScm ? "scm_system" : "portable_process"},
                        {"indexBackend", volTelemetry.indexBackend()},
                        {"mftDriveCount", volTelemetry.mftDriveCount},
                        {"fallbackDriveCount", volTelemetry.fallbackDriveCount},
                        {"excludedDrives", vp::volumeKeysToJsonArray(excludedKeys)},
                        {"volumes", std::move(volTelemetry.volumesJson)}
                    };
                }
                if (nlohmann::json folderResp;
                    tools3000::service::folder_pipe::tryHandleFolderIndexPipeAction(
                        act, reqJson, makeFolderPipeContext(), folderResp)) {
                    return folderResp;
                }
                if (act == "updateIndexExcludeDrives") {
                    namespace vp = tools3000::service::volume_policy;
                    const auto nextExcluded = reqJson.contains("excludeDrives")
                        ? vp::normalizeVolumeTokensJson(reqJson["excludeDrives"])
                        : (reqJson.contains("drives") ? vp::normalizeVolumeTokensJson(reqJson["drives"]) : std::vector<std::string>{});
                    const auto diff = g_IndexExcludeStore.updateVolumeKeys(nextExcluded);
                    if (!diff.addedKeys.empty() || !diff.removedKeys.empty()) {
                        invalidateContentPlanCache(
                            tools3000::service::content::ContentPlanInvalidationReason::ExcludeConfigChanged);
                    }
                    unloadVolumeKeysAsync(diff.addedKeys, "excluded via updateIndexExcludeDrives");
                    const size_t remounted = ensureRequestedVolumeKeysMounted(diff.removedKeys);
                    spdlog::info("Updated excluded index volumes: count={}, unloaded={}, remounted={}",
                                 diff.currentKeys.size(), diff.addedKeys.size(), remounted);
                    return {{"success", true}, {"persisted", diff.persisted},
                            {"excludedDrives", vp::volumeKeysToJsonArray(diff.currentKeys)},
                            {"unloaded", vp::volumeKeysToJsonArray(diff.addedKeys)},
                            {"mounted", vp::volumeKeysToJsonArray(diff.removedKeys)}};
                }
                if (act == "updateMemoryPolicy") {
                    if (reqJson.contains("memoryMode") && reqJson["memoryMode"].is_string()) {
                        const auto nextMode = parseServiceMemoryMode(reqJson["memoryMode"].get_ref<const std::string&>());
                        g_MemoryMode.store(static_cast<int>(nextMode), std::memory_order_release);
                        g_TrimmedDuringIdle.store(false, std::memory_order_release);
                        setAllParsersColdUsnBatching(false);
                        flushAllPendingUsnChanges();
                    }
                    if (reqJson.contains("idleTrimMinutes") &&
                        (reqJson["idleTrimMinutes"].is_number_integer() || reqJson["idleTrimMinutes"].is_number_unsigned())) {
                        const int64_t v = reqJson["idleTrimMinutes"].get<int64_t>();
                        g_IdleTrimMinutes.store(
                            static_cast<uint32_t>(std::clamp<int64_t>(v, 1, 120)),
                            std::memory_order_release);
                        g_TrimmedDuringIdle.store(false, std::memory_order_release);
                        setAllParsersColdUsnBatching(false);
                        flushAllPendingUsnChanges();
                    }
                    if (reqJson.contains("idleStopMinutes") &&
                        (reqJson["idleStopMinutes"].is_number_integer() || reqJson["idleStopMinutes"].is_number_unsigned())) {
                        const int64_t v = reqJson["idleStopMinutes"].get<int64_t>();
                        g_IdleStopMinutes.store(
                            static_cast<uint32_t>(std::clamp<int64_t>(v, 1, 1440)),
                            std::memory_order_release);
                    }
                    const auto activeMode = static_cast<ServiceMemoryMode>(g_MemoryMode.load(std::memory_order_acquire));
                    spdlog::info(
                        "Updated search service memory policy: mode={}, idleTrimMinutes={}, idleStopMinutes={}",
                        serviceMemoryModeToString(activeMode),
                        g_IdleTrimMinutes.load(std::memory_order_acquire),
                        g_IdleStopMinutes.load(std::memory_order_acquire));
                    return {
                        {"success", true},
                        {"memoryMode", serviceMemoryModeToString(activeMode)},
                        {"idleTrimMinutes", g_IdleTrimMinutes.load(std::memory_order_acquire)},
                        {"idleStopMinutes", g_IdleStopMinutes.load(std::memory_order_acquire)}
                    };
                }
                if (act == "trimMemory") {
                    const bool isManualTrim = reqJson.value("manual", true);
                    uint64_t beforeWs = 0;
                    uint64_t afterWs = 0;
                    PerformServiceMemoryTrim(&beforeWs, &afterWs, isManualTrim);
                    uint64_t curWs = 0;
                    uint64_t curPriv = 0;
                    querySelfMemoryUsage(curWs, curPriv);
                    return {
                        {"success", true},
                        {"running", true},
                        {"manual", isManualTrim},
                        {"beforeWorkingSetBytes", beforeWs},
                        {"afterWorkingSetBytes", afterWs},
                        {"workingSetBytes", curWs},
                        {"privateBytes", curPriv},
                        {"lastTrimmedAt", g_LastTrimmedAtMs.load(std::memory_order_acquire)}
                    };
                }
                if (act == "rebuild" || act == "reindex") {
                    markUserActivity();
                    const bool started = scheduleRebuild();
                    return {{"success", started}, {"rebuilding", started},
                            {"alreadyRunning", !started && g_RebuildInProgress.load()}};
                }
                if (act == "catchup" || act == "sync") {
                    ScopedInFlightUserQuery syncGuard;
                    markUserActivity();
                    const bool flushedPending = (flushAllPendingUsnChanges() > 0);
                    pruneRemovedVolumes();
                    bool anyUpdated = flushedPending;
                    for (const auto& parser : snapshotParsers()) {
                        if (!parser) continue;
                        uint64_t lastUsn = parser->getCurrentUsn();
                        if (parser->catchUpUsnJournal(lastUsn)) {
                            anyUpdated = true;
                        }
                    }
                    if (anyUpdated) {
                        invalidateContentPlanCache(
                            tools3000::service::content::ContentPlanInvalidationReason::ExplicitSyncCatchUp);
                        tools3000::service::launcher::AppsFolderCatalog::instance().invalidate();
                    }
                    return {{"success", true}, {"synced", true}, {"updated", anyUpdated}};
                }
                if (act == "syncVolumes") {
                    markUserActivity();
                    pruneRemovedVolumes();
                    const auto requested = reqJson.contains("drives")
                        ? tools3000::service::volume_policy::normalizeDriveJson(reqJson["drives"])
                        : std::vector<char>{};
                    return {{"success", true}, {"mounted", ensureRequestedDrivesMounted(requested)}};
                }
                if (act == "recordRun") {
                    markUserActivity();
                    if (reqJson.contains("path") && reqJson["path"].is_string()) {
                        const auto& pathUtf8 = reqJson["path"].get_ref<const std::string&>();
                        if (pathUtf8.size() > tools3000::service::search_limits::MaxPathUtf8Bytes) {
                            return {{"success", false}, {"error", "path exceeds limit"}};
                        }
                        std::wstring path = expandQueryEnvForClient(
                            StringToWString(pathUtf8), hClientToken, isSameUserProcessSid);
                        if (!tools3000::service::pipe_auth::isPathAllowedForClient(path, authSession)) {
                            return {{"success", false}, {"error", "access denied"}};
                        }
                        tools3000::service::db::RunHistoryManager::instance().recordRun(path);
                        return {{"success", true}};
                    }
                    return {{"success", false}};
                }
                if (act == "recordSearch") {
                    markUserActivity();
                    const auto parsed = tools3000::service::search_history_protocol::extractRecordSearchTerm(reqJson);
                    if (parsed.status == tools3000::service::search_history_protocol::SearchTermParseStatus::TooLong) {
                        return {{"success", false}, {"error", "query exceeds limit"}};
                    }
                    if (parsed.ok()) {
                        std::wstring q = StringToWString(parsed.term);
                        tools3000::service::db::SearchHistoryManager::instance().recordSearch(q);
                        return {{"success", true}};
                    }
                    return {{"success", false}};
                }
                if (act == "getSearchHistory") {
                    size_t limit = 30;
                    if (const auto it = reqJson.find("limit"); it != reqJson.end()) {
                        if (!it->is_number_integer() && !it->is_number_unsigned()) {
                            return {{"success", false}, {"error", "limit must be an integer"}};
                        }
                        if (it->is_number_unsigned()) {
                            limit = static_cast<size_t>((std::min<std::uint64_t>)(
                                it->get<std::uint64_t>(), tools3000::service::search_limits::MaxHistoryResults));
                        } else {
                            const auto value = it->get<std::int64_t>();
                            limit = value <= 0 ? 0 : static_cast<size_t>((std::min<std::int64_t>)(
                                value, tools3000::service::search_limits::MaxHistoryResults));
                        }
                    }
                    auto list = tools3000::service::db::SearchHistoryManager::instance().getRecentSearches(limit);
                    nlohmann::json arr = nlohmann::json::array();
                    for (const auto& item : list) {
                        arr.push_back({
                            {"search", WStringToString(item.search)},
                            {"searchCount", item.searchCount},
                            {"lastSearchDate", item.lastSearchDate}
                        });
                    }
                    return {{"success", true}, {"history", arr}};
                }
                if (act == "removeSearchHistory") {
                    const auto parsed = tools3000::service::search_history_protocol::extractRemoveSearchTerm(reqJson);
                    if (parsed.status == tools3000::service::search_history_protocol::SearchTermParseStatus::TooLong) {
                        return {{"success", false}, {"error", "search exceeds limit"}};
                    }
                    if (parsed.ok()) {
                        std::wstring q = StringToWString(parsed.term);
                        bool ok = tools3000::service::db::SearchHistoryManager::instance().removeSearch(q);
                        return {{"success", ok}};
                    }
                    return {{"success", false}};
                }
                if (act == "clearSearchHistory") {
                    tools3000::service::db::SearchHistoryManager::instance().clear();
                    return {{"success", true}};
                }
                if (act == "getDbStats") {
                    namespace vp = tools3000::service::volume_policy;
                    const auto stats = tools3000::service::db::DatabaseManager::instance().getStats();
                    const bool searchIndexReady = g_SearchIndexReady.load(std::memory_order_acquire);
                    const auto excludedKeys = g_IndexExcludeStore.getExcludedVolumeKeys();
                    auto volTel = collectAggregatedVolumeTelemetry(snapshotParsers(), excludedKeys, searchIndexReady);
                    const uint64_t effectiveRecords = volTel.totalMemRecords > 0 ? volTel.totalMemRecords : stats.totalRecords;
                    const uint32_t effectiveVolumes = volTel.totalVolumes > 0 ? volTel.totalVolumes : stats.volumeCount;
                    const int initialWorkers = g_InitialIndexWorkers.load(std::memory_order_acquire);
                    const int dynamicWorkers = g_DynamicIndexWorkers.load(std::memory_order_acquire);
                    const bool rebuildInProgress = g_RebuildInProgress.load(std::memory_order_acquire);
                    const bool snapshotInProgress = g_SnapshotInProgress.load(std::memory_order_acquire);
                    const bool isIndexing = !searchIndexReady || initialWorkers > 0 || dynamicWorkers > 0 ||
                                            rebuildInProgress || (volTel.indexedVolumes < volTel.totalVolumes);
                    const bool partialIndex = (volTel.indexedVolumes > 0) && !volTel.indexingVolumeKeys.empty();
                    if (volTel.activePhase == "idle" && snapshotInProgress) volTel.activePhase = "saving";
                    return {
                        {"success", true}, {"dbPath", WStringToString(stats.dbPath)},
                        {"dbSize", stats.fileSize}, {"timestamp", stats.timestamp},
                        {"totalRecords", effectiveRecords}, {"volumeCount", effectiveVolumes},
                        {"indexedVolumes", volTel.indexedVolumes}, {"totalVolumes", volTel.totalVolumes},
                        {"exists", stats.exists || volTel.totalMemRecords > 0},
                        {"indexing", isIndexing}, {"partialIndex", partialIndex},
                        {"indexingDrives", vp::drivesToJsonArray(volTel.indexingDrives)},
                        {"excludedDrives", vp::volumeKeysToJsonArray(excludedKeys)},
                        {"phase", volTel.activePhase}, {"activeDrive", volTel.activeDrive},
                        {"activeVolumeLabel", volTel.activeVolumeLabel},
                        {"scannedRecords", volTel.activeScanned}, {"estimatedRecords", volTel.activeEstimated},
                        {"progressPercent", volTel.computeProgressPercent(isIndexing)},
                        {"volumes", std::move(volTel.volumesJson)},
                        {"initialWorkers", initialWorkers}, {"dynamicWorkers", dynamicWorkers},
                        {"rebuildInProgress", rebuildInProgress}, {"snapshotInProgress", snapshotInProgress},
                        {"serviceRunMode", g_RunningAsWindowsService.load(std::memory_order_acquire) ? "scm_system" : "portable_process"},
                        {"indexBackend", volTel.indexBackend()},
                        {"mftDriveCount", volTel.mftDriveCount}, {"fallbackDriveCount", volTel.fallbackDriveCount},
                        {"runHistoryCount", tools3000::service::db::RunHistoryManager::instance().size()},
                        {"searchHistoryCount", tools3000::service::db::SearchHistoryManager::instance().size()}
                    };
                }
                if (act == "saveSnapshot") {
                    ScopedInFlightUserQuery snapshotActionGuard;
                    markUserActivity();
                    flushAllPendingUsnChanges();
                    const auto owners = snapshotParsers();
                    const auto allParsers = toRawParserPointers(owners);
                    bool ok = tools3000::service::db::DatabaseManager::instance().saveSnapshot(allParsers);
                    if (ok) {
                        const uint64_t savedTick = GetTickCount64();
                        recordPersistedUsns(allParsers);
                        g_LastSnapshotSavedTick.store(savedTick, std::memory_order_release);
                        g_LastFullCompactTick.store(savedTick, std::memory_order_release);
                    }
                    return {{"success", ok}};
                }
                if (act == "closeViewport") {
                    const uint64_t sid = reqJson.value("sessionId", uint64_t{0});
                    tools3000::service::viewport::ViewportSessionStore::instance().closeSession(
                        sid, effectiveClientSid);
                    return {{"success", true}};
                }
                if (act == "fetchViewportPage") {
                    ScopedInFlightUserQuery pageActiveGuard;
                    const auto pageT0 = std::chrono::steady_clock::now();
                    markUserActivity();
                    const uint64_t sid = reqJson.value("sessionId", uint64_t{0});
                    const size_t offset = static_cast<size_t>(reqJson.value("offset", uint64_t{0}));
                    const size_t limit = static_cast<size_t>(
                        reqJson.value("limit", static_cast<uint64_t>(tools3000::service::viewport::kDefaultPageSize)));
                    auto slice = tools3000::service::viewport::ViewportSessionStore::instance().fetchPage(
                        sid, offset, limit, effectiveClientSid, &authSession, /*hydrateMissingMetadata=*/true);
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
                    const auto histSnap = tools3000::service::db::RunHistoryManager::instance().captureSnapshot();
                    nlohmann::json arr = nlohmann::json::array();
                    for (const auto& r : slice.items) {
                        if (isExternalClient &&
                            tools3000::service::external_api::isSensitiveCredentialPath(r.fullPath)) {
                            continue;
                        }
                        const auto histStats = histSnap.lookup(r.fullPath);
                        arr.push_back({
                            {"name", WStringToString(r.fileName)},
                            {"path", WStringToString(r.fullPath)},
                            {"isDirectory", r.isDirectory},
                            {"size", r.fileSize},
                            {"creationTime", r.creationTime},
                            {"lastWriteTime", r.lastWriteTime},
                            {"lastAccessTime", r.lastAccessTime},
                            {"attributes", r.fileAttributes},
                            {"matchRank", r.matchRank},
                            {"runCount", histStats.runCount},
                            {"frecencyScore", histStats.frecencyScore}
                        });
                    }
                    const auto pageElapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
                        std::chrono::steady_clock::now() - pageT0).count();
                    return {
                        {"success", true},
                        {"stale", false},
                        {"sessionId", slice.sessionId},
                        {"offset", slice.offset},
                        {"totalMatched", slice.totalMatched},
                        {"elapsedMs", pageElapsedMs},
                        {"results", std::move(arr)}
                    };
                }
                if (act == "openViewport") {
                    ScopedInFlightUserQuery activeGuard;
                    const auto vpT0 = std::chrono::steady_clock::now();
                    markUserActivity();

                    std::wstring vpQuery;
                    if (reqJson.contains("query")) {
                        if (!reqJson["query"].is_string()) {
                            return {{"success", false}, {"results", nlohmann::json::array()}, {"error", "query must be a string"}};
                        }
                        const auto& qUtf8 = reqJson["query"].get_ref<const std::string&>();
                        if (qUtf8.size() > tools3000::service::search_limits::MaxQueryUtf8Bytes) {
                            return {{"success", false}, {"results", nlohmann::json::array()}, {"error", "query exceeds 1024-byte limit"}};
                        }
                        if (!qUtf8.empty()) {
                            vpQuery = expandQueryEnvForClient(
                                StringToWString(qUtf8), hClientToken, isSameUserProcessSid);
                        }
                    }

                    uint64_t vpQueryId = 0;
                    if (const auto qidIt = reqJson.find("queryId"); qidIt != reqJson.end() && !qidIt->is_null()) {
                        if (qidIt->is_number_unsigned()) vpQueryId = qidIt->get<uint64_t>();
                        else if (qidIt->is_number_integer() && qidIt->get<int64_t>() > 0) {
                            vpQueryId = static_cast<uint64_t>(qidIt->get<int64_t>());
                        }
                    }

                    const std::vector<char> vpDrives = reqJson.contains("drives")
                        ? tools3000::service::volume_policy::normalizeDriveJson(reqJson["drives"])
                        : std::vector<char>{};

                    SearchExcludeOptions vpExcludeOpts;
                    if (reqJson.contains("excludes") && reqJson["excludes"].is_array()) {
                        for (const auto& ex : reqJson["excludes"]) {
                            if (ex.is_string()) {
                                const auto& s = ex.get_ref<const std::string&>();
                                if (!s.empty() && s.size() <= tools3000::service::search_limits::MaxExcludeUtf8Bytes &&
                                    vpExcludeOpts.patterns.size() < tools3000::service::search_limits::MaxExcludeItems) {
                                    vpExcludeOpts.patterns.push_back(expandQueryEnvForClient(
                                        StringToWString(s), hClientToken, isSameUserProcessSid));
                                }
                            }
                        }
                    }
                    vpExcludeOpts.excludeHidden = reqJson.value("excludeHidden", false);
                    vpExcludeOpts.excludeSystem = reqJson.value("excludeSystem", false);
                    vpExcludeOpts.excludeFolders = reqJson.value("excludeFolders", false);
                    vpExcludeOpts.excludeFiles = reqJson.value("excludeFiles", false);
                    vpExcludeOpts.excludeShortcuts = reqJson.value("excludeShortcuts", false);

                    size_t vpMaxResults = 0;
                    if (const auto mrIt = reqJson.find("maxResults"); mrIt != reqJson.end() && !mrIt->is_null()) {
                        if (mrIt->is_number_unsigned()) {
                            const auto rawMr = mrIt->get<uint64_t>();
                            vpMaxResults = static_cast<size_t>((std::min<uint64_t>)(
                                rawMr, static_cast<uint64_t>((std::numeric_limits<size_t>::max)())));
                        } else if (mrIt->is_number_integer()) {
                            const auto rawMr = mrIt->get<int64_t>();
                            if (rawMr > 0) {
                                vpMaxResults = static_cast<size_t>(rawMr);
                            }
                        }
                    }

                    SearchParseOptions vpParseOpts;
                    if (reqJson.contains("pinyinEnabled") && reqJson["pinyinEnabled"].is_boolean()) {
                        vpParseOpts.pinyinEnabled = reqJson["pinyinEnabled"].get<bool>();
                    } else {
                        vpParseOpts.pinyinEnabled = (PRIMARYLANGID(GetUserDefaultUILanguage()) == LANG_CHINESE);
                    }
                    vpParseOpts.matchPath = reqJson.value("matchPath", false);
                    vpParseOpts.caseSensitive = reqJson.value("caseSensitive", false);

                    const std::string sortFieldStr = reqJson.value("sortField", std::string("relevance"));
                    const std::string sortDirStr = reqJson.value("sortDirection", std::string("asc"));
                    const std::string folderFileOrderStr = reqJson.value("folderFileOrder", std::string("mixed"));
                    const FolderFileOrder vpFolderFileOrder =
                        (folderFileOrderStr == "folders_first") ? FolderFileOrder::FoldersFirst :
                        (folderFileOrderStr == "files_first")   ? FolderFileOrder::FilesFirst :
                                                                  FolderFileOrder::Mixed;
                    const auto sortField = tools3000::service::viewport::parseSortField(sortFieldStr);
                    const bool sortAsc = (sortDirStr != "desc");
                    const size_t pageSize = std::clamp(
                        static_cast<size_t>(reqJson.value("pageSize", static_cast<uint64_t>(tools3000::service::viewport::kDefaultPageSize))),
                        tools3000::service::viewport::kMinPageSize,
                        tools3000::service::viewport::kMaxPageSize);

                    auto& epochTracker = tools3000::service::query::sharedEpochTracker();
                    const uint64_t serverEpoch = epochTracker.issueServerEpoch(vpQueryId);
                    g_QueryConcurrencyGate.notifyAll();
                    const auto vpCancelled = [&epochTracker, serverEpoch]() noexcept {
                        return !g_IsRunning.load(std::memory_order_acquire) ||
                               epochTracker.isServerEpochStale(serverEpoch);
                    };

                    const size_t maxHeavyConcurrency =
                        tools3000::service::lifecycle::computeMaxConcurrentHeavyQueries(
                            g_MainPipeWorkerCount.load(std::memory_order_acquire),
                            isSystemOrDbOnRotationalHdd());
                    auto lease = g_QueryConcurrencyGate.acquireOrCancel(maxHeavyConcurrency, vpCancelled);
                    if (!lease.acquired()) {
                        return {
                            {"success", false},
                            {"cancelled", true},
                            {"results", nlohmann::json::array()},
                            {"elapsedMs", 0}
                        };
                    }

                    setAllParsersColdUsnBatching(false);
                    flushAllPendingUsnChanges();
                    if (!vpDrives.empty()) {
                        ensureRequestedDrivesMounted(vpDrives);
                    }

                    const auto allParsers = snapshotParsers();
                    std::vector<std::shared_ptr<MftParser>> activeVolumes;
                    std::vector<char> vpIndexingDrives;
                    size_t totalIndexed = 0;
                    uint64_t combinedGen = 0;
                    selectActiveSearchVolumes(
                        allParsers,
                        vpDrives,
                        activeVolumes,
                        &vpIndexingDrives,
                        &totalIndexed,
                        &combinedGen);

                    if (vpExcludeOpts.excludeFolders && vpExcludeOpts.excludeFiles && vpExcludeOpts.excludeShortcuts) {
                        tools3000::service::viewport::ViewportSessionStore::instance().closeSession(
                            0, effectiveClientSid);
                        const auto vpElapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
                            std::chrono::steady_clock::now() - vpT0).count();
                        return {
                            {"success", true},
                            {"available", true},
                            {"status", "ready"},
                            {"sessionId", uint64_t{0}},
                            {"sessionMode", "filtered_empty"},
                            {"totalMatched", size_t{0}},
                            {"totalIndexedFiles", totalIndexed},
                            {"indexGeneration", combinedGen},
                            {"offset", 0},
                            {"pageSize", pageSize},
                            {"sortField", tools3000::service::viewport::sortFieldToString(sortField)},
                            {"sortDirection", sortAsc ? "asc" : "desc"},
                            {"elapsedMs", vpElapsedMs},
                            {"cancelled", false},
                            {"results", nlohmann::json::array()}
                        };
                    }

                    const bool isEmptyBrowse = vpQuery.empty();
                    const bool useDirectZeroCopy = isEmptyBrowse && (sortField == ViewportSortField::Relevance);
                    uint64_t newSessionId = 0;
                    size_t totalMatched = 0;
                    const char* sessionModeStr = "sorted_4b";
                    SearchDuplicateMode vpDuplicateMode = SearchDuplicateMode::None;
                    size_t vpDuplicateGroups = 0;

                    if (useDirectZeroCopy) {
                        // 模式 A（2,000 万行仅占 ~20 KB，零排序，毫秒直出！）
                        std::vector<MftParser::DirectVolumeChunkTable> tables(activeVolumes.size());
                        for (size_t vi = 0; vi < activeVolumes.size(); ++vi) {
                            if (vpCancelled()) {
                                return {{"success", false}, {"cancelled", true}, {"results", nlohmann::json::array()}, {"elapsedMs", 0}};
                            }
                            if (!activeVolumes[vi]->BuildDirectChunkTable(vpExcludeOpts, vpCancelled, tables[vi])) {
                                return {{"success", false}, {"cancelled", true}, {"results", nlohmann::json::array()}, {"elapsedMs", 0}};
                            }
                            totalMatched += static_cast<size_t>(tables[vi].totalLive);
                        }
                        if (vpMaxResults > 0 && totalMatched > vpMaxResults) {
                            totalMatched = vpMaxResults;
                        }
                        newSessionId = tools3000::service::viewport::ViewportSessionStore::instance()
                            .storeDirectChunkedSession(
                                effectiveClientSid,
                                authSession.isAdmin,
                                isExternalClient,
                                combinedGen,
                                activeVolumes,
                                vpExcludeOpts,
                                std::move(tables),
                                vpMaxResults);
                        sessionModeStr = "direct_chunked";
                    } else {
                        // 模式 B（有词检索或全盘显式列排序：4 字节紧凑编码 + 多核并行原地排序）
                        const SearchExpression vpExpr = isEmptyBrowse ? SearchExpression{} : SearchExpression::parse(vpQuery, vpParseOpts);
                        vpDuplicateMode = vpExpr.duplicateMode();
                        std::vector<ViewportSlotHit> allHits;
                        std::vector<std::pair<size_t, size_t>> volumeSpans;
                        volumeSpans.reserve(activeVolumes.size());
                        for (size_t vi = 0; vi < activeVolumes.size(); ++vi) {
                            if (vpCancelled()) {
                                return {{"success", false}, {"cancelled", true}, {"results", nlohmann::json::array()}, {"elapsedMs", 0}};
                            }
                            const size_t before = allHits.size();
                            activeVolumes[vi]->CollectViewportSlots(
                                static_cast<uint16_t>(vi),
                                vpQuery,
                                vpExcludeOpts,
                                vpCancelled,
                                vpParseOpts,
                                allHits,
                                &vpExpr);
                            volumeSpans.emplace_back(before, allHits.size());
                        }
                        if (vpCancelled()) {
                            return {{"success", false}, {"cancelled", true}, {"results", nlohmann::json::array()}, {"elapsedMs", 0}};
                        }

                        if (vpExpr.hasDuplicateFilter()) {
                            const auto dupeOutcome = tools3000::service::filterDuplicateViewportHits(
                                activeVolumes, vpDuplicateMode, allHits, volumeSpans, vpCancelled);
                            vpDuplicateGroups = dupeOutcome.totalGroups;
                            if (vpCancelled()) {
                                return {{"success", false}, {"cancelled", true}, {"results", nlohmann::json::array()}, {"elapsedMs", 0}};
                            }
                        }

                        totalMatched = allHits.size();
                        std::vector<ViewportSortKeyEntry> sortKeys;

                        if (vpExpr.hasDuplicateFilter() && sortField == ViewportSortField::Relevance) {
                            // 重复文件直觉默认排序：
                            // - sizedupe: 按 fileSize 降序 + 完整路径升序（最大浪费空间组自动置顶紧挨）
                            // - dupe: 按 filename 升序 + fileSize 降序（同名文件绝对紧挨方便对比）
                            if (!tools3000::service::sortDuplicateViewportHits(
                                    activeVolumes, vpDuplicateMode, allHits, sortKeys, vpCancelled)) {
                                return {{"success", false}, {"cancelled", true}, {"results", nlohmann::json::array()}, {"elapsedMs", 0}};
                            }
                            allHits.clear();
                            allHits.shrink_to_fit();
                        } else {
                            sortKeys.resize(totalMatched);
                            const bool needRunHistory =
                                (sortField == ViewportSortField::RunCount) ||
                                (sortField == ViewportSortField::Relevance && !isEmptyBrowse);
                            tools3000::service::db::RunHistorySnapshot runSnap;
                            std::unordered_set<std::wstring> runBasenames;
                            if (needRunHistory) {
                                runSnap = tools3000::service::db::RunHistoryManager::instance().captureSnapshot();
                                runBasenames = tools3000::service::viewport::buildRunHistoryBasenamesLower(runSnap);
                            }

                            for (size_t vi = 0; vi < activeVolumes.size(); ++vi) {
                                if (vpCancelled()) {
                                    return {{"success", false}, {"cancelled", true}, {"results", nlohmann::json::array()}, {"elapsedMs", 0}};
                                }
                                const auto [bIdx, eIdx] = volumeSpans[vi];
                                if (bIdx < eIdx) {
                                    activeVolumes[vi]->ExtractViewportSortKeys(
                                        allHits,
                                        bIdx,
                                        eIdx,
                                        sortField,
                                        isEmptyBrowse,
                                        needRunHistory ? &runSnap : nullptr,
                                        needRunHistory ? &runBasenames : nullptr,
                                        sortKeys,
                                        vpCancelled,
                                        vpFolderFileOrder);
                                }
                            }

                            // 排序键已全部提取完毕，立即释放 ViewportSlotHit 降低 2,000 万行内存峰值
                            allHits.clear();
                            allHits.shrink_to_fit();

                            if (!tools3000::service::viewport::sortViewportKeysParallel(
                                    sortKeys, sortField, sortAsc, isEmptyBrowse, vpCancelled)) {
                                return {{"success", false}, {"cancelled", true}, {"results", nlohmann::json::array()}, {"elapsedMs", 0}};
                            }
                        }

                        if (vpMaxResults > 0 && sortKeys.size() > vpMaxResults) {
                            sortKeys.resize(vpMaxResults);
                        }
                        totalMatched = sortKeys.size();

                        newSessionId = tools3000::service::viewport::ViewportSessionStore::instance()
                            .storeSortedSessionFromKeys(
                                effectiveClientSid,
                                authSession.isAdmin,
                                isExternalClient,
                                combinedGen,
                                sortField,
                                sortAsc,
                                activeVolumes,
                                sortKeys,
                                vpMaxResults);
                        sessionModeStr = "sorted_4b";
                    }

                    // 物化第 0 页（<= 256 行）
                    auto firstPage = tools3000::service::viewport::ViewportSessionStore::instance().fetchPage(
                        newSessionId, 0, pageSize, effectiveClientSid, &authSession, /*hydrateMissingMetadata=*/true);
                    const auto histSnap = tools3000::service::db::RunHistoryManager::instance().captureSnapshot();
                    nlohmann::json arr = nlohmann::json::array();
                    for (const auto& r : firstPage.items) {
                        if (isExternalClient &&
                            tools3000::service::external_api::isSensitiveCredentialPath(r.fullPath)) {
                            continue;
                        }
                        const auto histStats = histSnap.lookup(r.fullPath);
                        arr.push_back({
                            {"name", WStringToString(r.fileName)},
                            {"path", WStringToString(r.fullPath)},
                            {"isDirectory", r.isDirectory},
                            {"size", r.fileSize},
                            {"creationTime", r.creationTime},
                            {"lastWriteTime", r.lastWriteTime},
                            {"lastAccessTime", r.lastAccessTime},
                            {"attributes", r.fileAttributes},
                            {"matchRank", r.matchRank},
                            {"runCount", histStats.runCount},
                            {"frecencyScore", histStats.frecencyScore}
                        });
                    }
                    const auto vpElapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
                        std::chrono::steady_clock::now() - vpT0).count();
                    spdlog::debug(
                        "openViewport done: mode={}, queryLen={}, sort={}({}), totalMatched={}, totalIndexed={}, elapsedMs={}",
                        sessionModeStr, vpQuery.size(), sortFieldStr, sortAsc ? "asc" : "desc",
                        totalMatched, totalIndexed, vpElapsedMs);
                    nlohmann::json vpResp = {
                        {"success", true},
                        {"available", true},
                        {"status", "ready"},
                        {"sessionId", newSessionId},
                        {"sessionMode", sessionModeStr},
                        {"totalMatched", totalMatched},
                        {"totalIndexedFiles", totalIndexed},
                        {"indexGeneration", combinedGen},
                        {"offset", 0},
                        {"pageSize", pageSize},
                        {"sortField", tools3000::service::viewport::sortFieldToString(sortField)},
                        {"sortDirection", sortAsc ? "asc" : "desc"},
                        {"elapsedMs", vpElapsedMs},
                        {"cancelled", false},
                        {"results", std::move(arr)}
                    };
                    if (vpDuplicateMode != SearchDuplicateMode::None) {
                        vpResp["duplicateMode"] = (vpDuplicateMode == SearchDuplicateMode::FileSize) ? "size" : "name";
                        vpResp["duplicateGroups"] = vpDuplicateGroups;
                    }
                    if (!vpIndexingDrives.empty()) {
                        vpResp["partialIndex"] = true;
                        vpResp["indexingDrives"] = tools3000::service::volume_policy::drivesToJsonArray(vpIndexingDrives);
                    }
                    return vpResp;
                }
                if (act == "shutdown") {
                    const bool shouldSaveSnapshot = reqJson.value("saveSnapshot", false);
                    if (shouldSaveSnapshot) {
                        spdlog::info("Received graceful shutdown request with saveSnapshot=true, flushing USN snapshot.");
                        flushHistoryAndSaveSnapshotIfNeeded(false);
                    } else {
                        // 快照不在这里落盘：写一份要几百 MB，而下次启动导入快照时本就会用
                        // USN 日志补齐停机期间的变动，多花的磁盘代价换不来任何准确性。
                        spdlog::info("Received shutdown request from client, stopping service.");
                    }
                    RequestServiceShutdown();
                    return {{"success", true}, {"stopping", true}};
                }
            }

            if (reqJson.contains("query")) {
                if (!reqJson["query"].is_string()) {
                    return {{"results", nlohmann::json::array()}, {"error", "query must be a string"}};
                }
                const auto& queryUtf8 = reqJson["query"].get_ref<const std::string&>();
                if (queryUtf8.size() > tools3000::service::search_limits::MaxQueryUtf8Bytes) {
                    return {{"results", nlohmann::json::array()}, {"error", "query exceeds 1024-byte limit"}};
                }
                wQuery = expandQueryEnvForClient(
                    StringToWString(queryUtf8), hClientToken, isSameUserProcessSid);
            }
            if (const auto qidIt = reqJson.find("queryId"); qidIt != reqJson.end() && !qidIt->is_null()) {
                if (qidIt->is_number_unsigned()) {
                    queryId = qidIt->get<uint64_t>();
                } else if (qidIt->is_number_integer()) {
                    const auto v = qidIt->get<int64_t>();
                    if (v > 0) queryId = static_cast<uint64_t>(v);
                }
            }
            if (reqJson.contains("progressive") && reqJson["progressive"].is_boolean()) {
                progressive = reqJson["progressive"].get<bool>();
            }
            if (const auto cursorIt = reqJson.find("cursor"); cursorIt != reqJson.end() && !cursorIt->is_null()) {
                if (cursorIt->is_number_unsigned()) {
                    requestCursor = static_cast<size_t>(cursorIt->get<std::uint64_t>());
                } else if (cursorIt->is_number_integer()) {
                    const auto v = cursorIt->get<std::int64_t>();
                    if (v > 0) requestCursor = static_cast<size_t>(v);
                }
            }
            if (const auto planIt = reqJson.find("planId"); planIt != reqJson.end() && !planIt->is_null()) {
                if (planIt->is_number_unsigned()) {
                    requestedPlanId = planIt->get<std::uint64_t>();
                } else if (planIt->is_number_integer()) {
                    const auto v = planIt->get<std::int64_t>();
                    if (v > 0) requestedPlanId = static_cast<std::uint64_t>(v);
                }
            }
            if (reqJson.contains("searchMode") && reqJson["searchMode"].is_string()) {
                searchMode = reqJson["searchMode"].get<std::string>();
                if (searchMode != "name" && searchMode != "both" && searchMode != "content") {
                    return {{"results", nlohmann::json::array()}, {"error", "invalid search mode"}};
                }
            }
            if (reqJson.contains("drives") && reqJson["drives"].is_array()) {
                if (reqJson["drives"].size() > tools3000::service::search_limits::MaxDriveItems) {
                    return {{"results", nlohmann::json::array()}, {"error", "too many drives"}};
                }
                for (const auto& d : reqJson["drives"]) {
                    if (d.is_string()) {
                        std::string s = d.get<std::string>();
                        if (s.empty() || s.size() > 3 || !std::isalpha(static_cast<unsigned char>(s[0]))) {
                            return {{"results", nlohmann::json::array()}, {"error", "invalid drive"}};
                        }
                        enabledDrives.push_back(static_cast<char>(std::toupper(static_cast<unsigned char>(s[0]))));
                    } else {
                        return {{"results", nlohmann::json::array()}, {"error", "invalid drive"}};
                    }
                }
            } else if (reqJson.contains("drives") && !reqJson["drives"].is_null()) {
                return {{"results", nlohmann::json::array()}, {"error", "drives must be an array"}};
            }
            if (reqJson.contains("excludes") && reqJson["excludes"].is_array()) {
                if (reqJson["excludes"].size() > tools3000::service::search_limits::MaxExcludeItems) {
                    return {{"results", nlohmann::json::array()}, {"error", "too many exclude patterns"}};
                }
                for (const auto& ex : reqJson["excludes"]) {
                    if (!ex.is_string()) return {{"results", nlohmann::json::array()}, {"error", "invalid exclude pattern"}};
                    const auto& s = ex.get_ref<const std::string&>();
                    if (s.size() > tools3000::service::search_limits::MaxExcludeUtf8Bytes) {
                        return {{"results", nlohmann::json::array()}, {"error", "exclude pattern exceeds limit"}};
                    }
                    if (!s.empty()) {
                        excludeOpts.patterns.push_back(expandQueryEnvForClient(
                            StringToWString(s), hClientToken, isSameUserProcessSid));
                    }
                }
            } else if (reqJson.contains("excludes") && !reqJson["excludes"].is_null()) {
                return {{"results", nlohmann::json::array()}, {"error", "excludes must be an array"}};
            }
            if (reqJson.contains("excludeHidden") && reqJson["excludeHidden"].is_boolean()) {
                excludeOpts.excludeHidden = reqJson["excludeHidden"].get<bool>();
            }
            if (reqJson.contains("excludeSystem") && reqJson["excludeSystem"].is_boolean()) {
                excludeOpts.excludeSystem = reqJson["excludeSystem"].get<bool>();
            }
            if (reqJson.contains("pinyinEnabled") && reqJson["pinyinEnabled"].is_boolean()) {
                parseOpts.pinyinEnabled = reqJson["pinyinEnabled"].get<bool>();
            } else {
                parseOpts.pinyinEnabled = (PRIMARYLANGID(GetUserDefaultUILanguage()) == LANG_CHINESE);
            }
            if (reqJson.contains("matchPath") && reqJson["matchPath"].is_boolean()) {
                parseOpts.matchPath = reqJson["matchPath"].get<bool>();
            }
            if (reqJson.contains("caseSensitive") && reqJson["caseSensitive"].is_boolean()) {
                parseOpts.caseSensitive = reqJson["caseSensitive"].get<bool>();
            }
            if (reqJson.contains("limit")) {
                const auto& limit = reqJson["limit"];
                if (!limit.is_number_integer() && !limit.is_number_unsigned()) {
                    return {{"results", nlohmann::json::array()}, {"error", "limit must be an integer"}};
                }
                if (limit.is_number_unsigned()) {
                    const auto value = limit.get<std::uint64_t>();
                    if (value == 0) {
                        limitWasAutoZero = true;
                        requestedLimit = tools3000::service::search_limits::MaxResults;
                    } else {
                        requestedLimit = static_cast<size_t>((std::min<std::uint64_t>)(
                            value, tools3000::service::search_limits::MaxResults));
                    }
                } else {
                    const auto value = limit.get<std::int64_t>();
                    if (value <= 0) {
                        limitWasAutoZero = true;
                        requestedLimit = tools3000::service::search_limits::MaxResults;
                    } else {
                        requestedLimit = static_cast<size_t>((std::min<std::int64_t>)(
                            value, tools3000::service::search_limits::MaxResults));
                    }
                }
            }
            if (reqJson.contains("contentCustomExts") || reqJson.contains("contentDisabledExts")) {
                std::vector<std::wstring> customExts;
                std::vector<std::wstring> disabledExts;
                const auto readFormats = [&](const char* key, std::vector<std::wstring>& output, std::string& sigOut) {
                    const auto it = reqJson.find(key);
                    if (it == reqJson.end() || it->is_null()) return true;
                    if (!it->is_array() || it->size() > tools3000::service::search_limits::MaxFormatItems) return false;
                    for (const auto& item : *it) {
                        if (!item.is_string()) return false;
                        const auto& value = item.get_ref<const std::string&>();
                        if (value.empty() || value.size() > tools3000::service::search_limits::MaxFormatUtf8Bytes) return false;
                        output.push_back(StringToWString(value));
                        sigOut.append(value);
                        sigOut.push_back(',');
                    }
                    return true;
                };
                std::string customSig;
                std::string disabledSig;
                if (!readFormats("contentCustomExts", customExts, customSig) ||
                    !readFormats("contentDisabledExts", disabledExts, disabledSig)) {
                    return {{"results", nlohmann::json::array()}, {"error", "invalid content format list"}};
                }
                formatSignaturePart = customSig + "|" + disabledSig;
                requestFormatFilter = tools3000::service::content::ContentFormatFilter::fromLists(
                    customExts, disabledExts);
            }
            if (reqJson.contains("dialogPriorities") && reqJson["dialogPriorities"].is_array()) {
                for (const auto& item : reqJson["dialogPriorities"]) {
                    if (item.is_object() && item.contains("path") && item["path"].is_string()) {
                        std::wstring wp = expandQueryEnvForClient(
                            StringToWString(item["path"].get<std::string>()),
                            hClientToken,
                            isSameUserProcessSid);
                        if (!tools3000::service::pipe_auth::isPathAllowedForClient(wp, authSession)) {
                            continue;
                        }
                        for (auto& c : wp) c = std::towlower(c);
                        double sc = item.value("score", 3000.0);
                        if (!wp.empty()) dialogPriorities.emplace_back(std::move(wp), sc);
                    }
                }
            }
        } catch (const std::exception& error) {
            return {{"results", nlohmann::json::array()}, {"error", std::string("invalid request: ") + error.what()}};
        }
    } else {
        if (utf8Input.size() > tools3000::service::search_limits::MaxQueryUtf8Bytes) {
            return {{"results", nlohmann::json::array()}, {"error", "query exceeds 1024-byte limit"}};
        }
        wQuery = expandQueryEnvForClient(rawInput, hClientToken, isSameUserProcessSid);
    }
    ScopedInFlightUserQuery activeQueryGuard;
    const auto overallStartTime = std::chrono::steady_clock::now();
    markUserActivity();

    // 先推进单调服务端代次并立即唤醒排队门禁，确保任意旧查询在 0ms 内被作废让出管道 worker 与磁盘队列
    auto& epochTracker = tools3000::service::query::sharedEpochTracker();
    const uint64_t serverEpoch = epochTracker.issueServerEpoch(queryId);
    g_QueryConcurrencyGate.notifyAll();
    const auto isCancelled = [&epochTracker, serverEpoch]() noexcept {
        return !g_IsRunning.load(std::memory_order_acquire) ||
               epochTracker.isServerEpochStale(serverEpoch);
    };

    const size_t maxHeavyConcurrency =
        tools3000::service::lifecycle::computeMaxConcurrentHeavyQueries(
            g_MainPipeWorkerCount.load(std::memory_order_acquire),
            isSystemOrDbOnRotationalHdd());
    auto concurrencyLease = g_QueryConcurrencyGate.acquireOrCancel(maxHeavyConcurrency, isCancelled);
    if (!concurrencyLease.acquired()) {
        return {
            {"results", nlohmann::json::array()},
            {"cancelled", true},
            {"elapsedMs", 0}
        };
    }

    // 查询执行前强制退出冷态并毫秒级批量合并待处理 USN 变更，保证 100% 实时零漏文件
    setAllParsersColdUsnBatching(false);
    flushAllPendingUsnChanges();

    if (!enabledDrives.empty()) {
        ensureRequestedDrivesMounted(enabledDrives);
    }

    auto isDriveEnabled = [&](char driveLetter) {
        if (enabledDrives.empty()) return true;
        for (char d : enabledDrives) {
            if (std::toupper(d) == std::toupper(driveLetter)) return true;
        }
        return false;
    };

    const auto currentParsers = snapshotParsers();
    std::vector<std::shared_ptr<MftParser>> selectedQueryVolumes;
    size_t totalIndexedFiles = 0;
    std::vector<char> queryIndexingDrives;
    selectActiveSearchVolumes(
        currentParsers,
        enabledDrives,
        selectedQueryVolumes,
        &queryIndexingDrives,
        &totalIndexedFiles,
        nullptr);

    if (wQuery.empty()) {
        nlohmann::json emptyResp = {
            {"results", nlohmann::json::array()},
            {"totalIndexedFiles", totalIndexedFiles},
            {"elapsedMs", 0}
        };
        if (!queryIndexingDrives.empty()) {
            emptyResp["partialIndex"] = true;
            emptyResp["indexingDrives"] = tools3000::service::volume_policy::drivesToJsonArray(queryIndexingDrives);
        }
        return emptyResp;
    }

    SearchExpression expr = SearchExpression::parse(wQuery, parseOpts);
    const bool isExplicitContent = expr.hasContentFilter();
    const bool isContentRequest = isExplicitContent || searchMode == "content" || searchMode == "both";
    if (limitWasAutoZero && isContentRequest) {
        requestedLimit = tools3000::service::search_limits::DefaultContentMaxResults;
    }

    nlohmann::json responseJson = {{"results", nlohmann::json::array()}};

    auto buildContentPlanSignature = [&]() -> std::string {
        std::string sig;
        sig.reserve(256);
        sig.append(WStringToString(effectiveClientSid));
        sig.push_back(':');
        sig.push_back(authSession.isAdmin ? '1' : '0');
        sig.push_back('\x1f');
        sig.append(searchMode);
        sig.push_back('\x1f');
        sig.append(WStringToString(wQuery));
        sig.push_back('\x1f');
        std::vector<char> sortedDrives = enabledDrives;
        std::sort(sortedDrives.begin(), sortedDrives.end());
        for (char d : sortedDrives) sig.push_back(d);
        sig.push_back('\x1f');
        sig.push_back(excludeOpts.excludeHidden ? '1' : '0');
        sig.push_back(excludeOpts.excludeSystem ? '1' : '0');
        sig.push_back(parseOpts.pinyinEnabled ? '1' : '0');
        sig.push_back(parseOpts.matchPath ? '1' : '0');
        sig.push_back(parseOpts.caseSensitive ? '1' : '0');
        sig.push_back('\x1f');
        for (const auto& pat : excludeOpts.patterns) {
            sig.append(WStringToString(pat));
            sig.push_back(';');
        }
        sig.push_back('\x1f');
        sig.append(formatSignaturePart);
        sig.push_back('\x1f');
        sig.append(std::to_string(dialogPriorities.size()));
        if (!dialogPriorities.empty()) {
            sig.push_back(':');
            sig.append(WStringToString(dialogPriorities.front().first));
        }
        return sig;
    };

    const auto sharedHistorySnap = tools3000::service::db::RunHistoryManager::instance().captureSnapshot();

    const char systemDriveLetter = []() noexcept -> char {
        wchar_t winDir[MAX_PATH]{};
        const UINT len = GetSystemWindowsDirectoryW(winDir, MAX_PATH);
        if (len >= 2 && winDir[1] == L':' && std::iswalpha(winDir[0])) {
            return static_cast<char>(std::toupper(static_cast<unsigned char>(winDir[0])));
        }
        return 'C';
    }();

    auto runNameSearch = [&](const std::wstring& queryStr, size_t maxCount) -> std::vector<SearchResult> {
        const size_t perVolumeCap = authSession.isAdmin
            ? maxCount
            : (std::min)(
                  static_cast<size_t>(tools3000::service::search_limits::MaxResults),
                  (std::max)(maxCount * 4, static_cast<size_t>(512)));

        const auto parserOwners = snapshotParsers();
        std::vector<std::shared_ptr<MftParser>> activeParsers;
        selectActiveSearchVolumes(parserOwners, enabledDrives, activeParsers, nullptr, nullptr, nullptr);

        std::optional<SearchExpression> fallbackExpr;
        const SearchExpression& activeExpr = (queryStr == wQuery)
            ? expr
            : fallbackExpr.emplace(SearchExpression::parse(queryStr, parseOpts));

        if (activeExpr.hasDuplicateFilter()) {
            return tools3000::service::runCrossVolumeDuplicateSearch(
                activeParsers,
                queryStr,
                activeExpr,
                excludeOpts,
                parseOpts,
                isCancelled,
                maxCount,
                authSession.isAdmin,
                [&authSession](const std::wstring& fullPath) {
                    return tools3000::service::pipe_auth::isPathAllowedForClient(fullPath, authSession);
                },
                normalizeCandidatePathKey);
        }

        std::vector<std::vector<SearchResult>> perVolumeResults(activeParsers.size());
        // 每个卷的 `MftParser::Search` 内部已在叶级满血调用 `QueryThreadPool::parallelFor` 并行扫描全部分片，
        // 外层按卷顺序驱动并复用已预解析的 `activeExpr`，彻底消除多卷 (V+1) 倍重复解析与磁盘探测。
        for (size_t i = 0; i < activeParsers.size(); ++i) {
            if (isCancelled()) break;
            perVolumeResults[i] = activeParsers[i]->Search(
                queryStr, activeExpr, static_cast<int>(perVolumeCap), excludeOpts, isCancelled, parseOpts);
        }

        std::vector<SearchResult> results;
        std::unordered_set<std::wstring> existingLauncherStems;
        std::unordered_set<std::wstring> seenFullPaths;
        for (auto& volumeResults : perVolumeResults) {
            for (auto& candidate : volumeResults) {
                if (!tools3000::service::pipe_auth::isPathAllowedForClient(candidate.fullPath, authSession)) {
                    continue;
                }
                if (!seenFullPaths.insert(normalizeCandidatePathKey(candidate.fullPath)).second) {
                    continue;
                }
                if (tools3000::service::launcher::resolveResultPathTier(candidate) ==
                    tools3000::service::kPathTierAppLauncher) {
                    existingLauncherStems.insert(
                        tools3000::service::launcher::extractLauncherStemLower(candidate.fileName, true));
                }
                results.push_back(std::move(candidate));
            }
        }

        if (!isCancelled() && !isExplicitContent && isDriveEnabled(systemDriveLetter)) {
            auto uwpMatches = tools3000::service::launcher::AppsFolderCatalog::instance().queryMatchingApps(
                activeExpr,
                excludeOpts,
                existingLauncherStems,
                hClientToken,
                isSameUserProcessSid,
                effectiveClientSid,
                (std::min)(maxCount, static_cast<size_t>(64)));
            for (auto& appItem : uwpMatches) {
                results.push_back(std::move(appItem));
            }
        }

        tools3000::service::launcher::sortLauncherAwareResults(results, sharedHistorySnap);
        if (results.size() > maxCount) {
            results.resize(maxCount);
        }
        return results;
    };

    struct ContentBatchOutcome {
        std::vector<nlohmann::json> items;
        bool hasMore = false;
        size_t nextCursor = 0;
        uint64_t planId = 0;
        size_t totalCandidates = 0;
    };

    auto runContentSearch = [&](const ContentSearchPlan& plan, size_t maxCount) -> ContentBatchOutcome {
        namespace content_policy = tools3000::service::content;
        ContentBatchOutcome outcome;
        if (plan.contentTerms.empty() || maxCount == 0 || isCancelled()) {
            return outcome;
        }

        const content_policy::ContentFormatFilter* reqFilterPtr =
            requestFormatFilter.has_value() ? &(*requestFormatFilter) : nullptr;

        const std::string planSignature = progressive ? buildContentPlanSignature() : std::string{};
        std::shared_ptr<const std::vector<ContentCandidate>> candidatesPtr;
        std::shared_ptr<AdaptiveContentIoState> planIoState;
        std::shared_ptr<std::atomic<size_t>> planNextScanCursor;
        std::shared_ptr<content_policy::DeferredHeavyIndexQueue> planDeferredHeavy;
        uint64_t activePlanId = 0;
        size_t planBaseOffset = 0;

        if (progressive && requestCursor > 0 && requestedPlanId != 0) {
            if (auto cachedPlan = lookupCachedContentPlan(requestedPlanId, planSignature)) {
                candidatesPtr = std::move(cachedPlan->candidates);
                planIoState = std::move(cachedPlan->ioState);
                planNextScanCursor = std::move(cachedPlan->nextScanCursor);
                planDeferredHeavy = std::move(cachedPlan->deferredHeavy);
                activePlanId = cachedPlan->planId;
                planBaseOffset = cachedPlan->baseCursorOffset;
            }
        }

        if (!candidatesPtr) {
            const bool isMidFlightRebuild = (progressive && requestCursor > 0 && requestedPlanId != 0);
            std::unordered_set<std::wstring> inheritedScanned = isMidFlightRebuild
                ? lookupPlanAnchorScannedPaths(requestedPlanId, planSignature)
                : std::unordered_set<std::wstring>{};

            ContentCandidateOptions candidateOpts;
            candidateOpts.excludeOpts = excludeOpts;
            candidateOpts.formatFilter = reqFilterPtr;
            candidateOpts.dialogPriorities = dialogPriorities;
            candidateOpts.maxCandidates = 300000;
            {
                wchar_t pathBuf[MAX_PATH] = {};
                if (SUCCEEDED(SHGetFolderPathW(nullptr, CSIDL_PROFILE, hClientToken, 0, pathBuf))) {
                    candidateOpts.userProfileDirLower = pathBuf;
                    for (auto& c : candidateOpts.userProfileDirLower) c = static_cast<wchar_t>(std::towlower(c));
                    if (!candidateOpts.userProfileDirLower.empty()) {
                        candidateOpts.downloadsDirLower = candidateOpts.userProfileDirLower + L"\\downloads";
                    }
                }
                if (SUCCEEDED(SHGetFolderPathW(nullptr, CSIDL_DESKTOPDIRECTORY, hClientToken, 0, pathBuf))) {
                    candidateOpts.desktopDirLower = pathBuf;
                    for (auto& c : candidateOpts.desktopDirLower) c = static_cast<wchar_t>(std::towlower(c));
                }
                if (SUCCEEDED(SHGetFolderPathW(nullptr, CSIDL_PERSONAL, hClientToken, 0, pathBuf))) {
                    candidateOpts.documentsDirLower = pathBuf;
                    for (auto& c : candidateOpts.documentsDirLower) c = static_cast<wchar_t>(std::towlower(c));
                }
            }

            auto freshCandidates = std::make_shared<std::vector<ContentCandidate>>();
            std::vector<std::shared_ptr<MftParser>> contentParsers;
            selectActiveSearchVolumes(snapshotParsers(), enabledDrives, contentParsers, nullptr, nullptr, nullptr);
            for (const auto& parser : contentParsers) {
                if (!parser || !parser->isReadyForQuery()) continue;
                if (isCancelled()) return outcome;
                auto volumeCandidates = parser->CollectContentCandidates(
                    plan.fileFilterExpr, candidateOpts, isCancelled);
                for (auto& cand : volumeCandidates) {
                    if (!tools3000::service::pipe_auth::isPathAllowedForClient(cand.fullPath, authSession)) {
                        continue;
                    }
                    if (!inheritedScanned.empty() &&
                        inheritedScanned.find(normalizeCandidatePathKey(cand.fullPath)) != inheritedScanned.end()) {
                        continue;
                    }
                    freshCandidates->push_back(std::move(cand));
                }
            }

            if (isCancelled()) return outcome;
            if (freshCandidates->empty()) {
                if (isMidFlightRebuild) {
                    outcome.planId = requestedPlanId;
                    outcome.nextCursor = requestCursor;
                    outcome.totalCandidates = requestCursor;
                    outcome.hasMore = false;
                }
                return outcome;
            }

            if (!sharedHistorySnap.empty()) {
                for (auto& item : *freshCandidates) {
                    const double frecency = sharedHistorySnap.lookup(item.fullPath).frecencyScore;
                    if (frecency > 0.0) {
                        item.priorityScore += (std::min)(5000.0, frecency * 100.0);
                    }
                }
            }

            constexpr size_t GlobalContentCandidateCap = 300000;
            if (freshCandidates->size() > GlobalContentCandidateCap) {
                std::nth_element(
                    freshCandidates->begin(),
                    freshCandidates->begin() + GlobalContentCandidateCap,
                    freshCandidates->end(),
                    [](const ContentCandidate& a, const ContentCandidate& b) noexcept {
                        if (a.priorityScore != b.priorityScore) return a.priorityScore > b.priorityScore;
                        return a.lastWriteTime > b.lastWriteTime;
                    });
                freshCandidates->resize(GlobalContentCandidateCap);
            }

            // 三层快慢分级 + 显式重格式豁免 + 介质感知目录聚簇（统一由 ContentSearchPolicy.h SSOT 裁决）
            const bool explicitHeavyTarget = content_policy::queryExplicitlyTargetsHeavyFormat(plan.fileFilterExpr);
            content_policy::scheduleContentCandidatesWithLanes(*freshCandidates, explicitHeavyTarget);

            candidatesPtr = freshCandidates;
            if (progressive) {
                planBaseOffset = isMidFlightRebuild ? requestCursor : 0;
                activePlanId = storeCachedContentPlan(
                    planSignature,
                    candidatesPtr,
                    planBaseOffset,
                    std::move(inheritedScanned));
                if (auto freshCached = lookupCachedContentPlan(activePlanId, planSignature)) {
                    planIoState = std::move(freshCached->ioState);
                    planNextScanCursor = std::move(freshCached->nextScanCursor);
                    planDeferredHeavy = std::move(freshCached->deferredHeavy);
                }
                if (isMidFlightRebuild) {
                    rebindBothModeNameRemainderPlanId(requestedPlanId, activePlanId, planSignature);
                }
            }
        }

        if (!planDeferredHeavy) {
            planDeferredHeavy = std::make_shared<content_policy::DeferredHeavyIndexQueue>();
        }

        const auto& textCandidates = *candidatesPtr;
        const size_t localTotal = textCandidates.size();
        outcome.planId = activePlanId;
        outcome.totalCandidates = planBaseOffset + localTotal;

        const size_t rawRelCursor = (progressive && requestCursor > planBaseOffset)
            ? (requestCursor - planBaseOffset)
            : 0;
        const size_t startCursor = progressive
            ? (planNextScanCursor
                   ? (std::min)(planNextScanCursor->load(std::memory_order_acquire), localTotal)
                   : (std::min)(rawRelCursor, localTotal))
            : 0;
        if ((startCursor >= localTotal && planDeferredHeavy->empty()) || isCancelled()) {
            outcome.nextCursor = planBaseOffset + localTotal;
            outcome.hasMore = false;
            return outcome;
        }

        struct IndexedContentMatch {
            size_t candidateIdx = 0;
            int relevanceTier = 4;
            int relevanceScore = 150;
            nlohmann::json item;
        };

        auto& contentEngine = content_policy::ContentSearchEngine::instance();
        auto& slowBreaker = content_policy::SlowFileCircuitBreaker::instance();
        std::mutex resultsMutex;
        std::vector<IndexedContentMatch> indexedResults;
        std::mutex deferredDoneMutex;
        std::vector<size_t> completedDeferredIndices;
        std::atomic<size_t> matchCount{0};
        std::atomic<bool> sliceBudgetReached{false};

        const unsigned int hwThreads = std::thread::hardware_concurrency();
        const uint32_t ssdInitialWorkers = std::clamp(hwThreads / 2u, 4u, 8u);
        const uint32_t ssdMaxWorkers = std::clamp((hwThreads * 2u) / 3u, 6u, 12u);
        uint32_t ssdChosenWorkers = ssdInitialWorkers;
        bool ssdUseBackgroundIo = false;
        if (planIoState) {
            const uint32_t savedWorkers = planIoState->targetWorkers.load(std::memory_order_acquire);
            if (savedWorkers >= 2u && savedWorkers <= ssdMaxWorkers) {
                ssdChosenWorkers = savedWorkers;
            } else {
                planIoState->targetWorkers.store(ssdChosenWorkers, std::memory_order_release);
            }
            ssdUseBackgroundIo = planIoState->useBackgroundIo.load(std::memory_order_acquire);
        }
        std::atomic<size_t> nextIndex{startCursor};
        std::atomic<uint64_t> fastLaneCount{0};
        std::atomic<uint64_t> fastLaneTotalUs{0};
        const auto sliceStart = std::chrono::steady_clock::now();
        bool ranSsdSegment = false;

        auto checkSliceBudgetReached = [&]() -> bool {
            if (!progressive) return false;
            if (sliceBudgetReached.load(std::memory_order_relaxed)) return true;
            const auto sliceElapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
                std::chrono::steady_clock::now() - sliceStart).count();
            const size_t currentHits = matchCount.load(std::memory_order_relaxed);
            const bool exceeded = (requestCursor == 0 && planBaseOffset == 0)
                ? (currentHits >= tools3000::service::search_limits::ProgressiveFirstSliceMaxHits ||
                   (currentHits >= 1 && sliceElapsedMs >= tools3000::service::search_limits::ProgressiveFirstSliceWithHitsMs) ||
                   sliceElapsedMs >= tools3000::service::search_limits::ProgressiveFirstSliceEmptyBudgetMs)
                : (currentHits >= ProgressiveFollowupMaxBatchHits ||
                   sliceElapsedMs >= tools3000::service::search_limits::ProgressiveNextSliceBudgetMs);
            if (exceeded) {
                sliceBudgetReached.store(true, std::memory_order_relaxed);
            }
            return exceeded;
        };

        auto scanSingleCandidate = [&](size_t idx, bool fromDeferredQueue) {
            const auto& item = textCandidates[idx];
            if (fromDeferredQueue) {
                std::lock_guard<std::mutex> lk(deferredDoneMutex);
                completedDeferredIndices.push_back(idx);
            }
            try {
                if (tools3000::service::SensitivePathGuard::isSensitiveCredentialPath(item.fullPath)) {
                    return;
                }
                if (slowBreaker.hasCandidateEntry(item.fullPath)) {
                    const auto stamp = content_policy::queryFileCacheStampByPath(item.fullPath);
                    const uint64_t checkSize = stamp.valid ? stamp.fileSize : item.fileSize;
                    const uint64_t checkMtime = stamp.valid ? stamp.lastWriteTime : item.lastWriteTime;
                    if (slowBreaker.shouldSkip(item.fullPath, checkSize, checkMtime, GetTickCount64())) {
                        return;
                    }
                }

                const auto fileStart = std::chrono::steady_clock::now();
                constexpr int64_t kHeavyPerFileExtractBudgetMs = 1200;
                const int64_t perFileBudgetMs = item.isHeavyFormat
                    ? (std::max<int64_t>)(
                          tools3000::service::search_limits::PerFileContentExtractBudgetMs,
                          kHeavyPerFileExtractBudgetMs)
                    : tools3000::service::search_limits::PerFileContentExtractBudgetMs;
                bool perFileTimedOut = false;
                const auto perFileCancel = [&isCancelled, fileStart, perFileBudgetMs, &perFileTimedOut]() -> bool {
                    if (isCancelled()) return true;
                    const auto fileElapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
                        std::chrono::steady_clock::now() - fileStart).count();
                    if (fileElapsedMs >= perFileBudgetMs) {
                        perFileTimedOut = true;
                        return true;
                    }
                    return false;
                };

                std::vector<content_policy::ContentSnippet> snippets;
                const bool matched = contentEngine.searchFile(
                    item.fullPath,
                    plan.contentTerms,
                    plan.caseSensitive,
                    snippets,
                    3,
                    perFileCancel,
                    reqFilterPtr);

                const auto elapsedUs = std::chrono::duration_cast<std::chrono::microseconds>(
                    std::chrono::steady_clock::now() - fileStart).count();
                const int64_t fileElapsedMs = elapsedUs / 1000;
                if (!item.isHeavyFormat) {
                    fastLaneCount.fetch_add(1, std::memory_order_relaxed);
                    if (elapsedUs > 0) {
                        fastLaneTotalUs.fetch_add(static_cast<uint64_t>(elapsedUs), std::memory_order_relaxed);
                    }
                }

                if (!matched &&
                    fileElapsedMs >= content_policy::kSlowFileTripThresholdMs &&
                    (!isCancelled() || perFileTimedOut)) {
                    const auto stamp = content_policy::queryFileCacheStampByPath(item.fullPath);
                    const uint64_t recSize = stamp.valid ? stamp.fileSize : item.fileSize;
                    const uint64_t recMtime = stamp.valid ? stamp.lastWriteTime : item.lastWriteTime;
                    slowBreaker.recordSlowFile(
                        item.fullPath, recSize, recMtime,
                        static_cast<uint64_t>(fileElapsedMs), GetTickCount64());
                    spdlog::warn(
                        "Slow content extraction tripped circuit breaker: ext={}, sizeBytes={}, elapsedMs={}, heavy={}, timedOut={}",
                        content_policy::extractSanitizedExtensionUtf8(item.fileName),
                        recSize,
                        fileElapsedMs,
                        item.isHeavyFormat ? "true" : "false",
                        perFileTimedOut ? "true" : "false");
                }

                if (matched) {
                    const auto relevance = content_policy::assessContentRelevance(
                        snippets, plan.contentTerms, plan.caseSensitive);

                    uint64_t finalSize = item.fileSize;
                    uint64_t finalCreation = item.creationTime;
                    uint64_t finalWrite = item.lastWriteTime;
                    uint64_t finalAccess = 0;
                    uint32_t finalAttrs = 0;
                    WIN32_FILE_ATTRIBUTE_DATA attr{};
                    if (GetFileAttributesExW(item.fullPath.c_str(), GetFileExInfoStandard, &attr)) {
                        finalAttrs = attr.dwFileAttributes;
                        finalSize = (static_cast<uint64_t>(attr.nFileSizeHigh) << 32) |
                                    static_cast<uint64_t>(attr.nFileSizeLow);
                        finalCreation = (static_cast<uint64_t>(attr.ftCreationTime.dwHighDateTime) << 32) |
                                        static_cast<uint64_t>(attr.ftCreationTime.dwLowDateTime);
                        finalWrite = (static_cast<uint64_t>(attr.ftLastWriteTime.dwHighDateTime) << 32) |
                                     static_cast<uint64_t>(attr.ftLastWriteTime.dwLowDateTime);
                        finalAccess = (static_cast<uint64_t>(attr.ftLastAccessTime.dwHighDateTime) << 32) |
                                      static_cast<uint64_t>(attr.ftLastAccessTime.dwLowDateTime);
                    }

                    nlohmann::json snippetsJson = nlohmann::json::array();
                    for (const auto& snip : snippets) {
                        snippetsJson.push_back({
                            {"lineNumber", snip.lineNumber},
                            {"lineContent", WStringToString(snip.lineContent)},
                            {"matchOffset", snip.matchOffset},
                            {"matchLength", snip.matchLength}
                        });
                    }

                    const auto histStats = sharedHistorySnap.lookup(item.fullPath);
                    nlohmann::json itemJson = {
                        {"name", WStringToString(item.fileName)},
                        {"path", WStringToString(item.fullPath)},
                        {"isDirectory", false},
                        {"size", finalSize},
                        {"creationTime", finalCreation},
                        {"lastWriteTime", finalWrite},
                        {"lastAccessTime", finalAccess},
                        {"attributes", finalAttrs},
                        {"runCount", histStats.runCount},
                        {"frecencyScore", histStats.frecencyScore},
                        {"contentRelevanceTier", relevance.tier},
                        {"contentRelevanceScore", relevance.score},
                        {"snippets", std::move(snippetsJson)}
                    };

                    std::lock_guard<std::mutex> lock(resultsMutex);
                    if (indexedResults.size() < maxCount) {
                        indexedResults.push_back(IndexedContentMatch{
                            idx, relevance.tier, relevance.score, std::move(itemJson)});
                        matchCount.fetch_add(1, std::memory_order_relaxed);
                    }
                }
            } catch (const std::exception& e) {
                spdlog::warn("Exception while searching content (ext={}): {}",
                             content_policy::extractSanitizedExtensionUtf8(item.fileName), e.what());
            } catch (...) {
                spdlog::warn("Unknown exception while searching content (ext={})",
                             content_policy::extractSanitizedExtensionUtf8(item.fileName));
            }
        };

        // 介质分段 + Bulkhead 舱壁并发闸门循环（重型提取严格限流 1~2 路，其余 worker 全速扫快车道）
        while (!isCancelled() &&
               !checkSliceBudgetReached() &&
               matchCount.load(std::memory_order_relaxed) < maxCount) {
            const size_t segStart = nextIndex.load(std::memory_order_relaxed);
            if (segStart >= localTotal) break;
            const auto segPlan = tools3000::service::planContentSliceExecution(
                localTotal, segStart, static_cast<size_t>(ssdChosenWorkers),
                [&textCandidates](size_t i) {
                    const auto& c = textCandidates[i];
                    return tools3000::service::ContentSliceCandidateMeta{
                        c.isRotationalDisk, c.physicalDiskNumber, c.hasPhysicalDiskNumber};
                });
            if (segPlan.sliceEndCursor <= segStart || segPlan.workerCount == 0) break;
            const size_t segmentEnd = segPlan.sliceEndCursor;
            const bool useBackgroundIoMode = segPlan.isRotationalSlice ? true : ssdUseBackgroundIo;
            const size_t numWorkers = segPlan.isRotationalSlice ? static_cast<size_t>(1) : segPlan.workerCount;
            if (!segPlan.isRotationalSlice) ranSsdSegment = true;

            content_policy::HeavyFormatBulkhead heavyBulkhead(
                content_policy::computeHeavyBulkheadLimit(numWorkers));

            tools3000::service::QueryThreadPool::instance().parallelFor(
                numWorkers,
                [&, hClientToken, isSameUserProcessSid, useBackgroundIoMode, segmentEnd](size_t) {
                    ScopedBackgroundIoMode bgIoGuard(useBackgroundIoMode);
                    tools3000::service::pipe_auth::ScopedContentReadImpersonation impGuard(
                        hClientToken, isSameUserProcessSid, effectiveClientSid);
                    if (!impGuard.isAuthorized()) {
                        spdlog::error("Refusing unauthenticated content search worker (sid={}, err={})",
                                      WStringToString(effectiveClientSid), impGuard.lastError());
                        return;
                    }

                    const auto shouldStopWorker = [&]() -> bool {
                        if (isCancelled() || matchCount.load(std::memory_order_relaxed) >= maxCount) {
                            return true;
                        }
                        if (checkSliceBudgetReached()) {
                            heavyBulkhead.notifyAll();
                            return true;
                        }
                        return false;
                    };

                    while (!shouldStopWorker()) {
                        // 1. 若有延后重型队列且舱壁有余量，非阻塞优先消费 1 项
                        if (planDeferredHeavy->approxSize() > 0u) {
                            if (auto permit = heavyBulkhead.tryAcquire(); permit.acquired()) {
                                size_t deferredIdx = 0;
                                if (planDeferredHeavy->tryPop(deferredIdx)) {
                                    scanSingleCandidate(deferredIdx, /*fromDeferredQueue=*/true);
                                    continue;
                                }
                            } else if (planDeferredHeavy->approxSize() >=
                                       content_policy::kMaxDeferredHeavyQueuePerSlice) {
                                // 纯重型密集区（如显式 ext:pdf）受控等待舱壁空槽，避免队列无界膨胀
                                auto waitPermit = heavyBulkhead.acquireOrStop(shouldStopWorker);
                                if (!waitPermit.acquired()) break;
                                size_t deferredIdx = 0;
                                if (planDeferredHeavy->tryPop(deferredIdx)) {
                                    scanSingleCandidate(deferredIdx, /*fromDeferredQueue=*/true);
                                }
                                continue;
                            }
                        }

                        const size_t idx = nextIndex.fetch_add(1, std::memory_order_relaxed);
                        if (idx >= segmentEnd) break;

                        if (!textCandidates[idx].isHeavyFormat) {
                            scanSingleCandidate(idx, /*fromDeferredQueue=*/false);
                        } else if (auto permit = heavyBulkhead.tryAcquire(); permit.acquired()) {
                            scanSingleCandidate(idx, /*fromDeferredQueue=*/false);
                        } else {
                            // 舱壁满载：绝不阻塞快车道 worker，压入延后队列立刻去扫下一轻文件
                            planDeferredHeavy->push(idx);
                        }
                    }
                });

            const size_t segFinal = (std::min)(nextIndex.load(std::memory_order_relaxed), segmentEnd);
            nextIndex.store(segFinal, std::memory_order_relaxed);
            if (segFinal < segmentEnd) break;
        }

        // 尾段排空：主游标到达 localTotal 后继续受 Bulkhead 舱壁限流排空延后重型队列（0 漏扫）
        if (nextIndex.load(std::memory_order_relaxed) >= localTotal &&
            !planDeferredHeavy->empty() &&
            !isCancelled() &&
            !checkSliceBudgetReached() &&
            matchCount.load(std::memory_order_relaxed) < maxCount) {
            const size_t drainWorkers = (std::min)(
                content_policy::computeHeavyBulkheadLimit(static_cast<size_t>(ssdChosenWorkers)),
                planDeferredHeavy->approxSize());
            if (drainWorkers > 0u) {
                tools3000::service::QueryThreadPool::instance().parallelFor(
                    drainWorkers,
                    [&, hClientToken, isSameUserProcessSid](size_t) {
                        ScopedBackgroundIoMode bgIoGuard(ssdUseBackgroundIo);
                        tools3000::service::pipe_auth::ScopedContentReadImpersonation impGuard(
                            hClientToken, isSameUserProcessSid, effectiveClientSid);
                        if (!impGuard.isAuthorized()) return;
                        while (!isCancelled() &&
                               !checkSliceBudgetReached() &&
                               matchCount.load(std::memory_order_relaxed) < maxCount) {
                            size_t deferredIdx = 0;
                            if (!planDeferredHeavy->tryPop(deferredIdx)) break;
                            scanSingleCandidate(deferredIdx, /*fromDeferredQueue=*/true);
                        }
                    });
            }
        }

        // 切片后 AIMD 实时吞吐反馈（仅统计 Fast-Lane 纯文本单文件延迟，绝不被重型 IFilter 污染）
        const size_t localFinalCursor = (std::min)(nextIndex.load(std::memory_order_relaxed), localTotal);
        if (planNextScanCursor) {
            planNextScanCursor->store(localFinalCursor, std::memory_order_release);
        }
        const uint32_t chosenWorkers = ssdChosenWorkers;
        if (ranSsdSegment && planIoState && localFinalCursor > startCursor) {
            const uint64_t fastCnt = fastLaneCount.load(std::memory_order_relaxed);
            const uint64_t fastUs = fastLaneTotalUs.load(std::memory_order_relaxed);
            if (fastCnt >= 24) {
                const double avgFastSingleMs = (static_cast<double>(fastUs) / 1000.0) / static_cast<double>(fastCnt);
                if (avgFastSingleMs < 6.0) {
                    const uint32_t nextWorkers = (std::min)(ssdMaxWorkers, chosenWorkers + 2u);
                    planIoState->targetWorkers.store(nextWorkers, std::memory_order_release);
                    planIoState->useBackgroundIo.store(false, std::memory_order_release);
                } else if (avgFastSingleMs > 25.0) {
                    const uint32_t nextWorkers = (std::max)(4u, chosenWorkers / 2u);
                    planIoState->targetWorkers.store(nextWorkers, std::memory_order_release);
                    planIoState->useBackgroundIo.store(true, std::memory_order_release);
                }
            }
        }

        std::sort(
            indexedResults.begin(),
            indexedResults.end(),
            [](const IndexedContentMatch& a, const IndexedContentMatch& b) {
                if (a.relevanceTier != b.relevanceTier) return a.relevanceTier < b.relevanceTier;
                if (a.relevanceScore != b.relevanceScore) return a.relevanceScore > b.relevanceScore;
                return a.candidateIdx < b.candidateIdx;
            });

        outcome.items.reserve(indexedResults.size());
        for (auto& entry : indexedResults) {
            outcome.items.push_back(std::move(entry.item));
        }

        const auto pendingDeferredSet = planDeferredHeavy->snapshotPendingSet();
        if (progressive && activePlanId != 0) {
            recordPlanScannedRange(
                activePlanId, textCandidates, startCursor, localFinalCursor,
                &pendingDeferredSet, &completedDeferredIndices);
        }
        const size_t completedLocal = (localFinalCursor > pendingDeferredSet.size())
            ? (localFinalCursor - pendingDeferredSet.size())
            : 0u;
        outcome.nextCursor = planBaseOffset + completedLocal;
        outcome.hasMore = progressive &&
                          !isCancelled() &&
                          (localFinalCursor < localTotal || !pendingDeferredSet.empty());
        return outcome;
    };

    auto attachProgressiveMetadata = [&](const ContentBatchOutcome& outcome) {
        if (progressive) {
            responseJson["hasMore"] = outcome.hasMore;
            responseJson["nextCursor"] = outcome.nextCursor;
            responseJson["planId"] = outcome.planId;
            responseJson["totalCandidates"] = outcome.totalCandidates;
        }
    };

    if (isExplicitContent) {
        ContentSearchPlan explicitPlan = SearchExpression::buildContentPlan(wQuery, false, parseOpts);
        if (explicitPlan.contentTerms.empty()) {
            responseJson["results"] = nlohmann::json::array();
            responseJson["totalIndexedFiles"] = totalIndexedFiles;
            responseJson["elapsedMs"] = 0;
            if (progressive) {
                responseJson["hasMore"] = false;
                responseJson["nextCursor"] = 0;
                responseJson["planId"] = 0;
                responseJson["totalCandidates"] = 0;
            }
            return responseJson;
        }
        auto outcome = runContentSearch(explicitPlan, requestedLimit);
        attachProgressiveMetadata(outcome);
        for (auto& item : outcome.items) {
            responseJson["results"].push_back(std::move(item));
        }
    } else if (searchMode == "content") {
        ContentSearchPlan contentPlan = SearchExpression::buildContentPlan(wQuery, true, parseOpts);
        if (!contentPlan.contentTerms.empty()) {
            auto outcome = runContentSearch(contentPlan, requestedLimit);
            attachProgressiveMetadata(outcome);
            for (auto& item : outcome.items) {
                responseJson["results"].push_back(std::move(item));
            }
        } else if (progressive) {
            responseJson["hasMore"] = false;
            responseJson["nextCursor"] = 0;
            responseJson["planId"] = 0;
            responseJson["totalCandidates"] = 0;
        }
    } else if (searchMode == "both") {
        // Hybrid ("both") pagination state machine (`HIGH-15`):
        // Independently tracks filename pagination completion and content scan cursor (`contentHasMore`)
        // so abundant filename hits never starve or prematurely terminate document body scanning.
        ContentSearchPlan bothPlan = SearchExpression::buildContentPlan(wQuery, true, parseOpts);

        auto makeDedupKey = [](const std::wstring& path) {
            std::wstring norm;
            norm.reserve(path.size());
            for (wchar_t ch : path) {
                norm.push_back(ch == L'/' ? L'\\' : static_cast<wchar_t>(std::towlower(ch)));
            }
            return norm;
        };

        auto appendNameResultJson = [&](const SearchResult& result, std::unordered_set<std::wstring>& seenPaths) {
            if (!seenPaths.insert(makeDedupKey(result.fullPath)).second) {
                return;
            }
            std::string p = WStringToString(result.fullPath);
            const auto histStats = sharedHistorySnap.lookup(result.fullPath);
            responseJson["results"].push_back({
                {"name", WStringToString(result.fileName)},
                {"path", std::move(p)},
                {"isDirectory", result.isDirectory},
                {"size", result.fileSize},
                {"creationTime", result.creationTime},
                {"lastWriteTime", result.lastWriteTime},
                {"lastAccessTime", result.lastAccessTime},
                {"attributes", result.fileAttributes},
                {"matchRank", result.matchRank},
                {"runCount", histStats.runCount},
                {"frecencyScore", histStats.frecencyScore}
            });
        };

        std::unordered_set<std::wstring> seenPaths;

        if (!progressive) {
            auto nameMatches = runNameSearch(wQuery, requestedLimit);
            for (const auto& result : nameMatches) {
                appendNameResultJson(result, seenPaths);
            }
            const size_t remainingBudget = requestedLimit > responseJson["results"].size()
                ? (requestedLimit - responseJson["results"].size())
                : 0;
            if (!bothPlan.contentTerms.empty() && remainingBudget > 0) {
                auto contentOutcome = runContentSearch(bothPlan, remainingBudget);
                for (auto& item : contentOutcome.items) {
                    const std::wstring wp = StringToWString(item["path"].get<std::string>());
                    if (seenPaths.insert(makeDedupKey(wp)).second) {
                        responseJson["results"].push_back(std::move(item));
                        if (responseJson["results"].size() >= requestedLimit) break;
                    }
                }
            }
        } else if (requestCursor == 0 && requestedPlanId == 0) {
            auto allNameMatches = runNameSearch(wQuery, requestedLimit);
            if (bothPlan.contentTerms.empty()) {
                for (const auto& result : allNameMatches) {
                    appendNameResultJson(result, seenPaths);
                }
                ContentBatchOutcome emptyOutcome;
                attachProgressiveMetadata(emptyOutcome);
            } else {
                // Reserve at least 25% of `requestedLimit` (>= 1 slot when `requestedLimit >= 2`)
                // for first-slice content scanning so `nextCursor` advances and `hasMore` stays `true`
                // whenever body candidates remain unscanned (`HIGH-15`).
                size_t firstSliceNameCap = allNameMatches.size();
                if (requestedLimit >= 4 && firstSliceNameCap > (requestedLimit * 3) / 4) {
                    firstSliceNameCap = (requestedLimit * 3) / 4;
                } else if (requestedLimit >= 2 && firstSliceNameCap >= requestedLimit) {
                    firstSliceNameCap = requestedLimit - 1;
                }

                for (size_t i = 0; i < firstSliceNameCap; ++i) {
                    appendNameResultJson(allNameMatches[i], seenPaths);
                }

                const size_t contentBudget = requestedLimit > responseJson["results"].size()
                    ? (requestedLimit - responseJson["results"].size())
                    : 1;
                ContentBatchOutcome contentOutcome = runContentSearch(bothPlan, contentBudget);
                for (auto& item : contentOutcome.items) {
                    const std::wstring wp = StringToWString(item["path"].get<std::string>());
                    if (seenPaths.insert(makeDedupKey(wp)).second) {
                        responseJson["results"].push_back(std::move(item));
                        if (responseJson["results"].size() >= requestedLimit) break;
                    }
                }

                bool nameHasMore = (firstSliceNameCap < allNameMatches.size());
                if (!contentOutcome.hasMore && nameHasMore) {
                    // Content scan finished on the initial slice; immediately backfill deferred name matches.
                    size_t idx = firstSliceNameCap;
                    while (idx < allNameMatches.size() && responseJson["results"].size() < requestedLimit) {
                        appendNameResultJson(allNameMatches[idx], seenPaths);
                        ++idx;
                    }
                    nameHasMore = (idx < allNameMatches.size());
                    firstSliceNameCap = idx;
                }

                if (nameHasMore && contentOutcome.planId != 0) {
                    storeBothModeNameRemainder(
                        contentOutcome.planId,
                        buildContentPlanSignature(),
                        std::move(allNameMatches),
                        firstSliceNameCap);
                }

                const bool combinedHasMore = !isCancelled() && (contentOutcome.hasMore || (nameHasMore && contentOutcome.planId != 0));
                if (combinedHasMore && contentOutcome.nextCursor == 0) {
                    contentOutcome.nextCursor = 1;
                }
                contentOutcome.hasMore = combinedHasMore;
                attachProgressiveMetadata(contentOutcome);
            }
        } else {
            // Progressive continuation slice (`requestCursor > 0` or `requestedPlanId != 0`):
            // advance content scan first, then drain any deferred filename remainder once content completes.
            ContentBatchOutcome contentOutcome;
            if (!bothPlan.contentTerms.empty()) {
                contentOutcome = runContentSearch(bothPlan, requestedLimit);
                for (auto& item : contentOutcome.items) {
                    const std::wstring wp = StringToWString(item["path"].get<std::string>());
                    if (seenPaths.insert(makeDedupKey(wp)).second) {
                        responseJson["results"].push_back(std::move(item));
                        if (responseJson["results"].size() >= requestedLimit) break;
                    }
                }
            }

            bool nameHasMore = false;
            if (!contentOutcome.hasMore && responseJson["results"].size() < requestedLimit) {
                const uint64_t lookupPlanId = contentOutcome.planId != 0 ? contentOutcome.planId : requestedPlanId;
                const size_t remainSlots = requestedLimit - responseJson["results"].size();
                auto deferredNames = consumeBothModeNameRemainder(
                    lookupPlanId,
                    buildContentPlanSignature(),
                    remainSlots,
                    nameHasMore);
                for (const auto& result : deferredNames) {
                    appendNameResultJson(result, seenPaths);
                }
                if (contentOutcome.planId == 0) {
                    contentOutcome.planId = lookupPlanId;
                }
            }

            const bool combinedHasMore = !isCancelled() && (contentOutcome.hasMore || nameHasMore);
            if (combinedHasMore && contentOutcome.nextCursor <= requestCursor) {
                contentOutcome.nextCursor = requestCursor + 1;
            }
            contentOutcome.hasMore = combinedHasMore;
            attachProgressiveMetadata(contentOutcome);
        }
    } else {
        // Name-only fast mode
        auto nameMatches = runNameSearch(wQuery, requestedLimit);
        for (const auto& result : nameMatches) {
            const auto histStats = sharedHistorySnap.lookup(result.fullPath);
            responseJson["results"].push_back({
                {"name", WStringToString(result.fileName)},
                {"path", WStringToString(result.fullPath)},
                {"isDirectory", result.isDirectory},
                {"size", result.fileSize},
                {"creationTime", result.creationTime},
                {"lastWriteTime", result.lastWriteTime},
                {"lastAccessTime", result.lastAccessTime},
                {"attributes", result.fileAttributes},
                {"matchRank", result.matchRank},
                {"runCount", histStats.runCount},
                {"frecencyScore", histStats.frecencyScore}
            });
        }
    }

    if (isExternalClient && responseJson.contains("results") && responseJson["results"].is_array()) {
        nlohmann::json filtered = nlohmann::json::array();
        for (auto& item : responseJson["results"]) {
            const std::string p = item.value("path", "");
            if (!p.empty() && !tools3000::service::external_api::isSensitiveCredentialPath(StringToWString(p))) {
                filtered.push_back(std::move(item));
            }
        }
        responseJson["results"] = std::move(filtered);
    }

    const auto overallEndTime = std::chrono::steady_clock::now();
    const auto elapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(overallEndTime - overallStartTime).count();

    responseJson["totalIndexedFiles"] = totalIndexedFiles;
    responseJson["elapsedMs"] = elapsedMs;
    responseJson["queryId"] = queryId;
    responseJson["cancelled"] = isCancelled();
    if (!queryIndexingDrives.empty()) {
        responseJson["partialIndex"] = true;
        responseJson["indexingDrives"] = tools3000::service::volume_policy::drivesToJsonArray(queryIndexingDrives);
    }

    return responseJson;
}

namespace {

struct OverlappedIoTransfer {
    HANDLE m_event{nullptr};
    explicit OverlappedIoTransfer() {
        m_event = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    }
    ~OverlappedIoTransfer() {
        if (m_event) CloseHandle(m_event);
    }
    OverlappedIoTransfer(const OverlappedIoTransfer&) = delete;
    OverlappedIoTransfer& operator=(const OverlappedIoTransfer&) = delete;

    bool waitOne(HANDLE pipe, OVERLAPPED& ov, DWORD timeoutMs, DWORD& transferred) {
        HANDLE handles[2] = { ov.hEvent, g_ServiceStopEvent };
        DWORD count = (g_ServiceStopEvent != INVALID_HANDLE_VALUE && g_ServiceStopEvent != nullptr) ? 2 : 1;
        DWORD wait = WaitForMultipleObjects(count, handles, FALSE, timeoutMs);
        if (wait == WAIT_OBJECT_0) {
            return GetOverlappedResult(pipe, &ov, &transferred, FALSE) != FALSE;
        }
        CancelIoEx(pipe, &ov);
        DWORD ignored = 0;
        GetOverlappedResult(pipe, &ov, &ignored, TRUE);
        return false;
    }

    bool readExact(HANDLE pipe, char* buffer, size_t bytes, DWORD timeoutMs) {
        if (pipe == INVALID_HANDLE_VALUE || !buffer || bytes == 0) return false;
        const ULONGLONG deadline = (timeoutMs == INFINITE) ? (std::numeric_limits<ULONGLONG>::max)() : (GetTickCount64() + timeoutMs);
        size_t done = 0;
        while (done < bytes && g_IsRunning.load(std::memory_order_relaxed)) {
            const ULONGLONG now = GetTickCount64();
            if (now >= deadline) return false;
            const DWORD remainMs = (timeoutMs == INFINITE) ? INFINITE : static_cast<DWORD>(deadline - now);
            const DWORD want = static_cast<DWORD>((std::min<size_t>)(bytes - done, tools3000::service::pipe::IoChunkBytes));

            OVERLAPPED ov{};
            ResetEvent(m_event);
            ov.hEvent = m_event;
            DWORD moved = 0;
            if (!ReadFile(pipe, buffer + done, want, &moved, &ov)) {
                DWORD err = GetLastError();
                if (err != ERROR_IO_PENDING || !waitOne(pipe, ov, remainMs, moved)) {
                    return false;
                }
            }
            if (moved == 0) return false;
            done += moved;
        }
        return done == bytes;
    }

    bool writeExact(HANDLE pipe, const char* data, size_t bytes, DWORD timeoutMs) {
        if (pipe == INVALID_HANDLE_VALUE || !data || bytes == 0) return false;
        const ULONGLONG deadline = (timeoutMs == INFINITE) ? (std::numeric_limits<ULONGLONG>::max)() : (GetTickCount64() + timeoutMs);
        size_t done = 0;
        while (done < bytes && g_IsRunning.load(std::memory_order_relaxed)) {
            const ULONGLONG now = GetTickCount64();
            if (now >= deadline) return false;
            const DWORD remainMs = (timeoutMs == INFINITE) ? INFINITE : static_cast<DWORD>(deadline - now);
            const DWORD want = static_cast<DWORD>((std::min<size_t>)(bytes - done, tools3000::service::pipe::IoChunkBytes));

            OVERLAPPED ov{};
            ResetEvent(m_event);
            ov.hEvent = m_event;
            DWORD moved = 0;
            if (!WriteFile(pipe, data + done, want, &moved, &ov)) {
                DWORD err = GetLastError();
                if (err != ERROR_IO_PENDING || !waitOne(pipe, ov, remainMs, moved)) {
                    return false;
                }
            }
            if (moved == 0) return false;
            done += moved;
        }
        return done == bytes;
    }
};

}  // namespace

void PipeWorkerThread(
    std::string pipeName,
    std::wstring pipeExpectedSid,
    PSECURITY_DESCRIPTOR pipeDescriptor,
    SECURITY_ATTRIBUTES* pipeSecurity
) {
    namespace frame = tools3000::service::pipe;

    try {
    OverlappedIoTransfer transfer;
    HANDLE connectEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    struct EventGuard {
        HANDLE h;
        ~EventGuard() noexcept { if (h) CloseHandle(h); }
    } connectGuard{connectEvent};

    while (g_IsRunning.load()) {
        HANDLE hPipe = CreateNamedPipeA(
            pipeName.c_str(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            frame::IoChunkBytes, frame::IoChunkBytes, 0,
            pipeDescriptor ? pipeSecurity : nullptr
        );

        if (hPipe == INVALID_HANDLE_VALUE) {
            Sleep(200);
            continue;
        }

        OVERLAPPED connectOv{};
        ResetEvent(connectEvent);
        connectOv.hEvent = connectEvent;

        BOOL connected = ConnectNamedPipe(hPipe, &connectOv);
        DWORD connErr = GetLastError();
        bool isConnected = false;
        if (connected) {
            isConnected = true;
        } else if (connErr == ERROR_PIPE_CONNECTED) {
            isConnected = true;
        } else if (connErr == ERROR_IO_PENDING) {
            DWORD dummy = 0;
            if (transfer.waitOne(hPipe, connectOv, INFINITE, dummy)) {
                isConnected = true;
            }
        }

        if (isConnected && g_IsRunning.load()) {
            bool clientAuthEvaluated = false;
            tools3000::service::pipe_auth::PipeClientAuthSession authSession;

            while (g_IsRunning.load()) {
                try {
                char header[frame::HeaderSize] = {};
                if (!transfer.readExact(hPipe, header, sizeof(header), 60000)) break;

                uint32_t requestBytes = 0;
                if (!frame::decodeFrameHeader(header, requestBytes, frame::MaxRequestBytes)) {
                    spdlog::warn("Pipe: invalid or oversized request frame header, disconnecting client");
                    FlushFileBuffers(hPipe);
                    DisconnectNamedPipe(hPipe);
                    break;
                }

                std::string request(requestBytes, '\0');
                if (!transfer.readExact(hPipe, request.data(), requestBytes, 10000)) break;

                // Authenticate/impersonate AFTER initial client data has been read from the pipe
                // so Windows kernel ImpersonateNamedPipeClient never hits ERROR_CANNOT_IMPERSONATE.
                if (!clientAuthEvaluated) {
                    authSession = tools3000::service::pipe_auth::authenticatePipeClientAfterFirstRead(
                        hPipe, pipeExpectedSid);
                    clientAuthEvaluated = true;
                    if (!authSession.authorized) {
                        spdlog::warn(
                            "Pipe: client authentication failed (err={}), disconnecting immediately",
                            authSession.lastError
                        );
                        const std::string errBody =
                            R"({"results":[],"available":false,"error":"unauthorized pipe client"})";
                        const auto errHeader =
                            frame::encodeFrameHeader(static_cast<uint32_t>(errBody.size()));
                        transfer.writeExact(hPipe, errHeader.data(), errHeader.size(), 2000);
                        transfer.writeExact(hPipe, errBody.data(), errBody.size(), 2000);
                        FlushFileBuffers(hPipe);
                        DisconnectNamedPipe(hPipe);
                        break;
                    }

                    // Bind per-user history stores under client impersonation (`CRIT-05`):
                    // resolves `%LOCALAPPDATA%\Tools3000\service_user_data` using client token
                    // so `LocalSystem` never writes into user-writable directories as SYSTEM.
                    tools3000::service::db::RunHistoryManager::instance().bindClientUserContext(
                        authSession.clientToken,
                        authSession.isSameUserProcessSid,
                        authSession.clientSid
                    );
                    tools3000::service::db::SearchHistoryManager::instance().bindClientUserContext(
                        authSession.clientToken,
                        authSession.isSameUserProcessSid,
                        authSession.clientSid
                    );
                }

                nlohmann::json responseJson = ProcessSearchQuery(
                    StringToWString(request),
                    authSession
                );
                // 强制使用 UTF-8 replace 容错序列化，杜绝损坏文档内容片段或孤立 UTF-16 代理项触发
                // `nlohmann::json::type_error` 逃逸 `std::thread` 导致 `ucrtbase.dll 0xc0000409 (BEX64)`！
                const std::string response = responseJson.dump(
                    -1, ' ', false, nlohmann::json::error_handler_t::replace);
                if (!frame::fitsInFrame(response.size())) {
                    spdlog::error("Pipe: response exceeds single-frame limit ({} bytes), disconnecting client", response.size());
                    break;
                }

                const auto responseHeader =
                    frame::encodeFrameHeader(static_cast<uint32_t>(response.size()));
                if (!transfer.writeExact(hPipe, responseHeader.data(), responseHeader.size(), 10000)) break;
                if (!transfer.writeExact(hPipe, response.data(), response.size(), 30000)) break;
                } catch (const std::exception& e) {
                    spdlog::error("Pipe worker caught exception while processing request: {}", e.what());
                    const std::string errBody =
                        R"({"results":[],"available":true,"error":"internal search request error"})";
                    const auto errHeader =
                        frame::encodeFrameHeader(static_cast<uint32_t>(errBody.size()));
                    (void)transfer.writeExact(hPipe, errHeader.data(), errHeader.size(), 2000);
                    (void)transfer.writeExact(hPipe, errBody.data(), errBody.size(), 2000);
                    break;
                } catch (...) {
                    spdlog::error("Pipe worker caught unknown exception while processing request");
                    break;
                }
            }
        }

        CancelIo(hPipe);
        DisconnectNamedPipe(hPipe);
        CloseHandle(hPipe);
    }
    } catch (const std::exception& e) {
        spdlog::error("PipeWorkerThread terminated on exception: {}", e.what());
    } catch (...) {
        spdlog::error("PipeWorkerThread terminated on unknown exception");
    }
}

void IPCServerThread() {
    spdlog::info("IPC Server Thread started.");

    // Build restricted DACL + Medium Mandatory Integrity Label (`S:(ML;;NW;;;ME)`) before creating pipes.
    PSECURITY_DESCRIPTOR pipeDescriptor = nullptr;
    SECURITY_ATTRIBUTES pipeSecurity{sizeof(SECURITY_ATTRIBUTES), nullptr, FALSE};
    PSECURITY_DESCRIPTOR compatPipeDescriptor = nullptr;
    SECURITY_ATTRIBUTES compatPipeSecurity{sizeof(SECURITY_ATTRIBUTES), nullptr, FALSE};

    struct DescriptorCleanupGuard {
        PSECURITY_DESCRIPTOR& mainDesc;
        PSECURITY_DESCRIPTOR& compatDesc;
        ~DescriptorCleanupGuard() noexcept {
            if (compatDesc) {
                LocalFree(compatDesc);
                compatDesc = nullptr;
            }
            if (mainDesc) {
                LocalFree(mainDesc);
                mainDesc = nullptr;
            }
        }
    } descriptorGuard{pipeDescriptor, compatPipeDescriptor};

    try {
    const std::optional<std::wstring> securitySddl = g_UseKernelServicePipeSddl
        ? std::optional<std::wstring>(tools3000::service::pipe_endpoint::makeKernelServiceSecurityDescriptor())
        : tools3000::service::pipe_endpoint::makeSecurityDescriptor(g_SearchClientSid);
    if (!securitySddl || !ConvertStringSecurityDescriptorToSecurityDescriptorW(
            securitySddl->c_str(), SDDL_REVISION_1, &pipeDescriptor, nullptr)) {
        const DWORD securityError = GetLastError();
        spdlog::error("Failed to create restricted named pipe security descriptor: {}", securityError);
        g_IsRunning.store(false, std::memory_order_release);
        if (g_ServiceStopEvent != INVALID_HANDLE_VALUE) SetEvent(g_ServiceStopEvent);
        return;
    }
    pipeSecurity.lpSecurityDescriptor = pipeDescriptor;

    if (!g_CompatTokenPipeName.empty() && !g_CompatTokenClientSid.empty()) {
        const auto compatSddl =
            tools3000::service::pipe_endpoint::makeSecurityDescriptor(g_CompatTokenClientSid);
        if (compatSddl && ConvertStringSecurityDescriptorToSecurityDescriptorW(
                compatSddl->c_str(), SDDL_REVISION_1, &compatPipeDescriptor, nullptr)) {
            compatPipeSecurity.lpSecurityDescriptor = compatPipeDescriptor;
        }
    }

    const size_t mainPipeWorkerCount = tools3000::service::lifecycle::computeMainPipeWorkerCount(
        std::thread::hardware_concurrency());
    g_MainPipeWorkerCount.store(mainPipeWorkerCount, std::memory_order_release);
    const size_t compatPipeWorkerCount = (compatPipeDescriptor != nullptr)
        ? tools3000::service::lifecycle::kCompatPipeWorkerCount
        : 0u;
    tools3000::service::lifecycle::ScopedThreadVectorGuard pipeWorkers(mainPipeWorkerCount + compatPipeWorkerCount);
    tools3000::service::lifecycle::ScopedThreadVectorGuard indexThreads;
    tools3000::service::lifecycle::ScopedThreadGuard hotplugThread;
    tools3000::service::lifecycle::ScopedThreadGuard memoryWatchdogThread;

    // 逆序栈展开兜底守卫：若后续初始化或运行期抛出任何异常，先通知所有线程退出再由上述 RAII 守卫安全 join，
    // 绝不因 `joinable()` 的 `std::thread` 析构触发 `std::terminate()` (`0xc0000409`)。
    struct IpcAbnormalExitGuard {
        bool normalShutdown = false;
        ~IpcAbnormalExitGuard() noexcept {
            if (!normalShutdown) {
                g_IsRunning.store(false, std::memory_order_release);
                g_QueryConcurrencyGate.notifyAll();
                if (g_ServiceStopEvent != INVALID_HANDLE_VALUE && g_ServiceStopEvent != nullptr) {
                    SetEvent(g_ServiceStopEvent);
                }
                if (HWND hotplugHwnd = g_HotplugWindow.exchange(nullptr, std::memory_order_acq_rel)) {
                    PostMessageW(hotplugHwnd, WM_CLOSE, 0, 0);
                }
                try {
                    stopBackgroundJobs();
                } catch (...) {
                }
            }
        }
    } abnormalExitGuard;

    for (size_t i = 0; i < mainPipeWorkerCount; ++i) {
        pipeWorkers.emplace_back(
            PipeWorkerThread,
            g_SearchPipeName,
            g_SearchClientSid,
            pipeDescriptor,
            &pipeSecurity
        );
    }
    if (compatPipeDescriptor != nullptr) {
        for (size_t i = 0; i < compatPipeWorkerCount; ++i) {
            pipeWorkers.emplace_back(
                PipeWorkerThread,
                g_CompatTokenPipeName,
                g_CompatTokenClientSid,
                compatPipeDescriptor,
                &compatPipeSecurity
            );
        }
    }
    spdlog::info("Launched {} restricted named pipe worker(s) before index initialization", pipeWorkers.size());

    // Note (`CRIT-05`): RunHistoryManager and SearchHistoryManager are bound per-connection
    // under the authenticated low-privilege client token (`%LOCALAPPDATA%\Tools3000\service_user_data`),
    // never initialized globally under `LocalSystem` in user-writable directories.
    const std::wstring resolvedDbPath = resolveServiceDbPath();
    tools3000::service::db::DatabaseManager::instance().init(resolvedDbPath);
    g_IndexExcludeStore.initAndLoad(tools3000::service::db::DatabaseManager::instance().getDbPath());
    spdlog::info("Search index snapshot path initialized: {}",
                 WStringToString(tools3000::service::db::DatabaseManager::instance().getDbPath()));

    g_AcceptBackgroundJobs.store(true, std::memory_order_release);
    g_DynamicWorkers.setAccepting(true);

    // 扫描全部本地固定卷（传统盘符卷 + 无盘符目录挂载卷，统一由 VolumeMountPolicy 按 Everything 1.5 去重策略发现）
    g_KnownDriveMask.store(GetLogicalDrives(), std::memory_order_release);
    char isolatedOnlyDrive = '\0';
    if (!g_IsolatedPortableToken.empty()) {
        wchar_t envBuf[8]{};
        if (GetEnvironmentVariableW(L"TOOLS3000_TEST_ONLY_DRIVE", envBuf, 8) > 0 && envBuf[0] != L'\0') {
            isolatedOnlyDrive = tools3000::common::volume_mount::toUpperAsciiDrive(envBuf[0]);
        }
    }
    std::vector<std::shared_ptr<MftParser>> initialParsers;
    for (const auto& desc : tools3000::common::volume_mount::enumerateLocalFixedVolumes(isolatedOnlyDrive)) {
        if (!g_IsRunning.load()) break;
        if (g_IndexExcludeStore.isExcludedVolume(desc.volumeKey, desc.driveLetter)) {
            spdlog::info("Skipping excluded volume {} during automatic indexing", desc.volumeKey);
            continue;
        }
        auto parser = std::make_shared<MftParser>();
        parser->setRealTimeValidation(true);
        if (parser->Initialize(desc)) {
            registerVolumeDeviceNotify(parser);
            initialParsers.push_back(std::move(parser));
        }
    }

    {
        std::unique_lock<std::shared_mutex> lock(g_ParsersMutex);
        g_MftParsers = initialParsers;
    }
    g_ParsersAssembled.store(true, std::memory_order_release);

    // 按需唤醒时零拷贝挂载 EASYDB03（毫秒级）+ 校验重放 EASYDL01 轻量侧车，或兼容加载旧版 V2 快照
    std::vector<MftParser*> rawParsers = toRawParserPointers(initialParsers);
    bool needsV3Upgrade = false;
    bool deltaSidecarLoaded = false;
    const auto loadStart = std::chrono::steady_clock::now();
    bool snapshotLoaded = tools3000::service::db::DatabaseManager::instance().loadSnapshot(
        rawParsers, &needsV3Upgrade, &deltaSidecarLoaded);
    const auto loadElapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now() - loadStart).count();

    auto launchGroupedInitialScans = [&indexThreads](const std::vector<std::shared_ptr<MftParser>>& toScan, const char* tag) {
        const auto diskGroups = groupVolumesByPhysicalDisk(toScan);
        for (const auto& group : diskGroups) {
            g_InitialIndexWorkers.fetch_add(1, std::memory_order_relaxed);
            try {
                indexThreads.emplace_back([group, tag]() noexcept {
                    struct ScopedInitCountGuard {
                        ~ScopedInitCountGuard() noexcept {
                            g_InitialIndexWorkers.fetch_sub(1, std::memory_order_release);
                        }
                    } initCountGuard;
                    try {
                        ScopedBackgroundIoMode bgIo(
                            tools3000::service::ServiceStoragePolicy::shouldUseBackgroundIoForVolumeScan(
                                groupContainsRotationalDisk(group)));
                        for (const auto& pShared : group) {
                            if (!pShared || !g_IsRunning.load(std::memory_order_acquire)) break;
                            const std::string volKey = pShared->getVolumeKey();
                            try {
                                pShared->EnumerateFiles();
                                if (g_IsRunning.load(std::memory_order_acquire) && !pShared->isVolumeRemoved()) {
                                    pShared->StartListening();
                                }
                                spdlog::info("Indexed volume {} ({})", volKey, tag);
                            } catch (const std::exception& e) {
                                spdlog::error("Initial indexing failed on volume {}: {}", volKey, e.what());
                            } catch (...) {
                                spdlog::error("Initial indexing failed on volume {} with unknown exception", volKey);
                            }
                        }
                    } catch (...) {
                    }
                });
            } catch (...) {
                g_InitialIndexWorkers.fetch_sub(1, std::memory_order_release);
            }
        }
    };

    if (snapshotLoaded) {
        const uint64_t loadedTick = GetTickCount64();
        g_LastSnapshotSavedTick.store(loadedTick, std::memory_order_release);
        g_LastFullCompactTick.store(loadedTick, std::memory_order_release);
        const auto startup = tools3000::service::summarizeStartupSnapshotLoad(
            initialParsers, deltaSidecarLoaded, needsV3Upgrade);
        // 将与磁盘快照/侧车游标严格同步的卷登记为已持久化，避免启动后无意义的重复落盘。
        if (!startup.unchangedPersistedParsers.empty()) recordPersistedUsns(startup.unchangedPersistedParsers);
        spdlog::info(
            "Loaded database snapshot from Tools3000.db in {} ms (mapped={} MB, privateIndex={} MB, deltaRecs={}, deltaLoaded={}, catchUpSpan={} MB, rescanned={}, compactNow={}, allMapped={}, needsV3Upgrade={})",
            loadElapsedMs, startup.loadStats.totalMappedBaselineBytes / (1024ULL * 1024ULL), startup.loadStats.totalPrivateIndexBytes / (1024ULL * 1024ULL),
            startup.loadStats.totalDeltaRecords, deltaSidecarLoaded ? "true" : "false",
            startup.maxCatchUpUsnSpanBytes / (1024ULL * 1024ULL), startup.anyCatchUpRescanned ? "true" : "false",
            startup.shouldCompactAfterCatchUp ? "true" : "false", startup.loadStats.allPopulatedVolumesMapped ? "true" : "false", needsV3Upgrade ? "true" : "false");
        if (!startup.missingParsers.empty()) launchGroupedInitialScans(startup.missingParsers, "volume was unpopulated in snapshot");
        if (startup.snapshotReason != nullptr) {
            scheduleSnapshot(initialParsers, startup.snapshotReason);
        } else {
            HeapCompact(GetProcessHeap(), 0);
        }
    } else {
        spdlog::info("No valid database snapshot found, performing full MFT scan and building initial index...");
        launchGroupedInitialScans(initialParsers, "initial scan");
        // 初始全量索引完成后在后台异步保存快照
        scheduleSnapshot(initialParsers, "Initial");
    }
    spdlog::info("Search index launched for {} volume(s)", initialParsers.size());
    markUserActivity();
    g_SearchIndexReady.store(true, std::memory_order_release);

    hotplugThread = tools3000::service::lifecycle::ScopedThreadGuard(DeviceHotplugWatcherThread);
    memoryWatchdogThread = tools3000::service::lifecycle::ScopedThreadGuard(MemoryPolicyWatchdogThread);

    pipeWorkers.joinAll();
    g_SearchIndexReady.store(false, std::memory_order_release);
    g_ParsersAssembled.store(false, std::memory_order_release);
    g_VolumeNotifyRegistry.unregisterAll();
    memoryWatchdogThread.join();
    if (HWND hotplugHwnd = g_HotplugWindow.exchange(nullptr, std::memory_order_acq_rel)) {
        PostMessageW(hotplugHwnd, WM_CLOSE, 0, 0);
    }
    hotplugThread.join();
    stopBackgroundJobs();
    indexThreads.joinAll();
    std::vector<std::shared_ptr<MftParser>> remainingParsers;
    {
        std::unique_lock<std::shared_mutex> lock(g_ParsersMutex);
        remainingParsers = std::move(g_MftParsers);
        g_MftParsers.clear();
    }
    for (auto& parser : remainingParsers) {
        if (parser) {
            try {
                parser->StopListening();
            } catch (...) {
            }
        }
    }
    // 在进程进入静态析构期前显式收口历史刷盘线程与异步目录刷新线程，彻底杜绝退出期 join 竞态
    try {
        tools3000::service::db::RunHistoryManager::instance().flush();
        tools3000::service::db::SearchHistoryManager::instance().save();
    } catch (...) {
    }
    tools3000::service::launcher::AppsFolderCatalog::instance().shutdown();
    tools3000::service::QueryThreadPool::instance().shutdown();
    stopBackgroundJobs();
    abnormalExitGuard.normalShutdown = true;
    spdlog::info("IPC Server Thread stopped.");
    } catch (const std::exception& e) {
        spdlog::error("IPCServerThread terminated on exception: {}", e.what());
        g_IsRunning.store(false, std::memory_order_release);
        if (g_ServiceStopEvent != INVALID_HANDLE_VALUE && g_ServiceStopEvent != nullptr) {
            SetEvent(g_ServiceStopEvent);
        }
        try {
            tools3000::service::db::RunHistoryManager::instance().flush();
            tools3000::service::db::SearchHistoryManager::instance().save();
        } catch (...) {
        }
        tools3000::service::launcher::AppsFolderCatalog::instance().shutdown();
        tools3000::service::QueryThreadPool::instance().shutdown();
    } catch (...) {
        spdlog::error("IPCServerThread terminated on unknown exception");
        g_IsRunning.store(false, std::memory_order_release);
        if (g_ServiceStopEvent != INVALID_HANDLE_VALUE && g_ServiceStopEvent != nullptr) {
            SetEvent(g_ServiceStopEvent);
        }
        try {
            tools3000::service::db::RunHistoryManager::instance().flush();
            tools3000::service::db::SearchHistoryManager::instance().save();
        } catch (...) {
        }
        tools3000::service::launcher::AppsFolderCatalog::instance().shutdown();
        tools3000::service::QueryThreadPool::instance().shutdown();
    }
}

// --------------------------------------------------------------------------------------
// Service Control
// --------------------------------------------------------------------------------------
uint32_t countRemainingInteractiveUserSessions(uint32_t excludedSessionId) {
    try {
        PWTS_SESSION_INFOW rawSessions = nullptr;
        DWORD sessionCount = 0;
        if (!WTSEnumerateSessionsW(WTS_CURRENT_SERVER_HANDLE, 0, 1, &rawSessions, &sessionCount) || !rawSessions) {
            spdlog::warn("WTSEnumerateSessionsW failed (err={}); keeping search service running conservatively.", GetLastError());
            return 1;
        }
        std::vector<tools3000::service::lifecycle::SessionDescriptor> descriptors;
        descriptors.reserve(sessionCount);
        for (DWORD i = 0; i < sessionCount; ++i) {
            descriptors.push_back({rawSessions[i].SessionId, rawSessions[i].State});
        }
        WTSFreeMemory(rawSessions);
        return tools3000::service::lifecycle::countRemainingInteractiveSessions(descriptors, excludedSessionId);
    } catch (...) {
        return 1;
    }
}

bool beginServiceStopPending(DWORD checkPoint) {
    try {
        std::lock_guard<std::mutex> lock(g_ServiceStatusMutex);
        if (g_ServiceStatus.dwCurrentState != SERVICE_RUNNING) {
            return false;
        }
        g_ServiceStatus.dwControlsAccepted = 0;
        g_ServiceStatus.dwCurrentState = SERVICE_STOP_PENDING;
        g_ServiceStatus.dwWin32ExitCode = 0;
        g_ServiceStatus.dwCheckPoint = checkPoint;
        g_ServiceStatus.dwWaitHint = tools3000::service::lifecycle::kGracefulStopWaitHintMs;
        if (g_StatusHandle) {
            SetServiceStatus(g_StatusHandle, &g_ServiceStatus);
        }
        return true;
    } catch (...) {
        return false;
    }
}

DWORD WINAPI ServiceCtrlHandlerEx(DWORD dwControl, DWORD dwEventType, LPVOID lpEventData, LPVOID lpContext) {
    (void)lpContext;
    if (dwControl == SERVICE_CONTROL_INTERROGATE) {
        return NO_ERROR;
    }
    if (tools3000::service::lifecycle::shouldStopOnServiceControl(dwControl)) {
        if (dwControl == SERVICE_CONTROL_SHUTDOWN || dwControl == SERVICE_CONTROL_PRESHUTDOWN) {
            armServiceShutdownHardWatchdog("SERVICE_CONTROL_SHUTDOWN");
        }
        spdlog::info("Service stop control received (ctrlCode={}).", dwControl);
        if (beginServiceStopPending(4) && g_ServiceStopEvent != INVALID_HANDLE_VALUE && g_ServiceStopEvent != nullptr) {
            SetEvent(g_ServiceStopEvent);
        }
        return NO_ERROR;
    }
    if (tools3000::service::lifecycle::isDeviceEventControl(dwControl)) {
        handleVolumeDeviceEvent(dwEventType, lpEventData);
        return NO_ERROR;
    }
    if (dwControl == SERVICE_CONTROL_SESSIONCHANGE) {
        if (dwEventType == WTS_SESSION_LOGOFF) {
            const uint32_t loggedOffSessionId = lpEventData
                ? reinterpret_cast<const WTSSESSION_NOTIFICATION*>(lpEventData)->dwSessionId
                : tools3000::service::lifecycle::kInvalidSessionId;
            const uint32_t remaining = countRemainingInteractiveUserSessions(loggedOffSessionId);
            if (tools3000::service::lifecycle::shouldStopOnSessionChange(dwEventType, remaining)) {
                spdlog::info(
                    "All interactive user sessions logged off (sessionId={}); flushing snapshot and stopping search service so next boot starts clean.",
                    loggedOffSessionId);
                if (beginServiceStopPending(5) && g_ServiceStopEvent != INVALID_HANDLE_VALUE && g_ServiceStopEvent != nullptr) {
                    SetEvent(g_ServiceStopEvent);
                }
            } else {
                spdlog::info(
                    "Session {} logged off, {} interactive session(s) remain active; keeping search service running.",
                    loggedOffSessionId,
                    remaining);
            }
        }
        return NO_ERROR;
    }
    return ERROR_CALL_NOT_IMPLEMENTED;
}

void WINAPI ServiceMain(DWORD argc, LPTSTR *argv) {
    g_RunningAsWindowsService.store(true, std::memory_order_release);
    g_StatusHandle = RegisterServiceCtrlHandlerExW(SERVICE_NAME, ServiceCtrlHandlerEx, nullptr);
    if (!g_StatusHandle) return;

    g_ShutdownSnapshotFlushed.store(false, std::memory_order_release);

    {
        std::lock_guard<std::mutex> lock(g_ServiceStatusMutex);
        ZeroMemory(&g_ServiceStatus, sizeof(g_ServiceStatus));
        g_ServiceStatus.dwServiceType = SERVICE_WIN32_OWN_PROCESS;
        g_ServiceStatus.dwControlsAccepted = 0;
        g_ServiceStatus.dwCurrentState = SERVICE_START_PENDING;
        g_ServiceStatus.dwWin32ExitCode = 0;
        g_ServiceStatus.dwServiceSpecificExitCode = 0;
        g_ServiceStatus.dwCheckPoint = 0;
        SetServiceStatus(g_StatusHandle, &g_ServiceStatus);
    }

    if (!configurePipeEndpoint(argc, argv)) {
        std::lock_guard<std::mutex> lock(g_ServiceStatusMutex);
        g_ServiceStatus.dwCurrentState = SERVICE_STOPPED;
        g_ServiceStatus.dwWin32ExitCode = ERROR_INVALID_PARAMETER;
        g_ServiceStatus.dwCheckPoint = 1;
        SetServiceStatus(g_StatusHandle, &g_ServiceStatus);
        return;
    }

    g_ServiceStopEvent = CreateEvent(NULL, TRUE, FALSE, NULL);
    if (!g_ServiceStopEvent) {
        std::lock_guard<std::mutex> lock(g_ServiceStatusMutex);
        g_ServiceStatus.dwControlsAccepted = 0;
        g_ServiceStatus.dwCurrentState = SERVICE_STOPPED;
        g_ServiceStatus.dwWin32ExitCode = GetLastError();
        g_ServiceStatus.dwCheckPoint = 1;
        SetServiceStatus(g_StatusHandle, &g_ServiceStatus);
        return;
    }

    {
        std::lock_guard<std::mutex> lock(g_ServiceStatusMutex);
        g_ServiceStatus.dwControlsAccepted = tools3000::service::lifecycle::acceptedServiceControls();
        g_ServiceStatus.dwCurrentState = SERVICE_RUNNING;
        g_ServiceStatus.dwWin32ExitCode = 0;
        g_ServiceStatus.dwCheckPoint = 0;
        g_ServiceStatus.dwWaitHint = 0;
        SetServiceStatus(g_StatusHandle, &g_ServiceStatus);
    }

    spdlog::info("Service started successfully.");
    g_IsRunning = true;

    // Start IPC Thread under RAII guard so any exception or early exit cleanly stops & joins it.
    {
        tools3000::service::lifecycle::ScopedThreadGuard ipcThread(IPCServerThread);

        // Wait for stop event
        WaitForSingleObject(g_ServiceStopEvent, INFINITE);

        // 在销毁内存解析器前落盘最新 USN 增量快照（由一次性原子标志防重复写盘），
        // 确保快速启动关机 / 注销 / 系统重启后下次按需启动搜索服务时秒级恢复、无需重扫全盘。
        try {
            flushHistoryAndSaveSnapshotIfNeeded(false);
        } catch (...) {
        }

        RequestServiceShutdown();
        ipcThread.join();
    }

    CloseHandle(g_ServiceStopEvent);
    g_ServiceStopEvent = INVALID_HANDLE_VALUE;
    {
        std::lock_guard<std::mutex> lock(g_ServiceStatusMutex);
        g_ServiceStatus.dwControlsAccepted = 0;
        g_ServiceStatus.dwCurrentState = SERVICE_STOPPED;
        g_ServiceStatus.dwWin32ExitCode = 0;
        g_ServiceStatus.dwCheckPoint = 3;
        g_ServiceStatus.dwWaitHint = 0;
        SetServiceStatus(g_StatusHandle, &g_ServiceStatus);
    }
    spdlog::info("Service stopped successfully.");
    disarmServiceShutdownHardWatchdog();
}

using tools3000::service::runtime_support::SingleInstanceLockResult;

static SingleInstanceLockResult AcquireSingleInstanceLock() {
    return tools3000::service::runtime_support::acquireServiceSingleInstanceLock();
}

int main(int argc, char** argv) {
    // 进程外短命 COM IFilter 隔离 Worker 极速入口：
    // 绝不初始化主服务日志/单实例锁/SCM/MFT/DB/管道，单次 STA 提取完毕直接 ExitProcess。
    for (int i = 1; i < argc; ++i) {
        if (argv[i] && std::string_view(argv[i]) == "--ifilter-worker") {
            return tools3000::service::content::runOutOfProcessIFilterWorkerEntry();
        }
    }

    InitLogger();
    const auto lockResult = AcquireSingleInstanceLock();
    if (lockResult == SingleInstanceLockResult::AlreadyRunning) {
        spdlog::info("Another Tools3000_Service instance is already running, exiting.");
        return 0;
    }
    if (lockResult == SingleInstanceLockResult::Failed) return 1;

    if (argc > 1 && std::string(argv[1]) == "--debug") {
        int wideArgc = 0;
        LPWSTR* wideArgv = CommandLineToArgvW(GetCommandLineW(), &wideArgc);
        const bool configured = wideArgv && configurePipeEndpoint(static_cast<DWORD>(wideArgc), wideArgv);
        if (wideArgv) LocalFree(wideArgv);
        if (!configured) return 1;
        spdlog::info("Running in debug mode (Console).");
        g_ShutdownSnapshotFlushed.store(false, std::memory_order_release);
        SetConsoleCtrlHandler(StandaloneConsoleCtrlHandler, TRUE);
        g_ServiceStopEvent = CreateEvent(NULL, TRUE, FALSE, NULL);
        g_IsRunning = true;
        {
            tools3000::service::lifecycle::ScopedThreadGuard ipcThread(IPCServerThread);
            std::cout << "Press ENTER to stop..." << std::endl;
            std::cin.get();
            try {
                flushHistoryAndSaveSnapshotIfNeeded(false);
            } catch (...) {
            }
            RequestServiceShutdown();
            ipcThread.join();
        }
        SetConsoleCtrlHandler(StandaloneConsoleCtrlHandler, FALSE);
        CloseHandle(g_ServiceStopEvent);
        g_ServiceStopEvent = INVALID_HANDLE_VALUE;
        return 0;
    }

    SERVICE_TABLE_ENTRYW ServiceTable[] = {
        {(LPWSTR)SERVICE_NAME, (LPSERVICE_MAIN_FUNCTIONW)ServiceMain},
        {NULL, NULL}
    };
    
    if (!StartServiceCtrlDispatcherW(ServiceTable)) {
        DWORD err = GetLastError();
        if (err == ERROR_FAILED_SERVICE_CONTROLLER_CONNECT) {
            // 当非 SCM 服务环境（如便携版、免安装模式或主程序子进程拉起）直接执行时，自动退化为独立后台管道服务进程
            int wideArgc = 0;
            LPWSTR* wideArgv = CommandLineToArgvW(GetCommandLineW(), &wideArgc);
            const bool configured = wideArgv && configurePipeEndpoint(static_cast<DWORD>(wideArgc), wideArgv);
            if (wideArgv) LocalFree(wideArgv);
            if (!configured) return 1;
            spdlog::info("Running in standalone background mode (per-user named pipe server).");
            SetProcessShutdownParameters(0x200, SHUTDOWN_NORETRY);
            g_ShutdownSnapshotFlushed.store(false, std::memory_order_release);
            SetConsoleCtrlHandler(StandaloneConsoleCtrlHandler, TRUE);
            g_ServiceStopEvent = CreateEvent(NULL, TRUE, FALSE, NULL);
            g_IsRunning = true;
            IPCServerThread();
            SetConsoleCtrlHandler(StandaloneConsoleCtrlHandler, FALSE);
            CloseHandle(g_ServiceStopEvent);
            g_ServiceStopEvent = INVALID_HANDLE_VALUE;
            disarmServiceShutdownHardWatchdog();
            return 0;
        }
        spdlog::error("StartServiceCtrlDispatcher failed: {}.", err);
        return 1;
    }
    return 0;
}
