#include "core/plugin/IPlugin.h"
#include "core/Tools3000Version.h"
#include "core/logger/Logger.h"
#include "core/stats/StatsManager.h"
#include "core/ipc/MessageBridge.h"
#include "core/i18n/UiI18n.h"
#include "core/i18n/RegionPreferences.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/hotkey/ContextualShortcutPolicy.h"
#include "core/hotkey/HotkeyConflictValidator.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/utils/ReapableThreadSlot.h"
#include "core/utils/ShellIntegrationManager.h"
#include "core/utils/WinUtils.h"
#include "search/ServiceStartupPolicy.h"
#include "search/BrowserBookmarkIndex.h"
#include "search/EverythingIpcBridge.h"
#include "search/InstalledAppIndex.h"
#include "search/SearchInteractionHandlers.h"
#include "search/SearchHotkeySettingsSync.h"
#include "search/SearchPinnedItems.h"
#include "search/SearchExclusionConfig.h"
#include "search/SearchPropertyExtractor.h"
#include "search/SearchQueryConfigUtils.h"
#include "search/SystemCommandCatalog.h"
#include "search/SearchFolderIndexBridge.h"
#include "search/UserFolderIndexWorker.h"
#include "core/ipc/WindowKitController.h"
#include "common/search_protocol/PipeProtocol.h"
#include "common/search_protocol/PipeEndpoint.h"
#include "service/SearchHistoryProtocol.h"
#include "common/search_protocol/SearchRequestLimits.h"
#include "common/VolumeMountPolicy.h"
#include <windows.h>
#include <sddl.h>
#include <shellapi.h>
#include <tlhelp32.h>
#include <shlobj.h>
#include <nlohmann/json.hpp>
#include <algorithm>
#include <atomic>
#include <cstddef>
#include <cstdint>
#include <string>
#include <array>
#include <bcrypt.h>
#include <filesystem>
#include <mutex>
#include <optional>
#include <thread>
#include <unordered_map>
#include <unordered_set>
#include <vector>

namespace {

std::string g_searchPipe;
std::string g_kernelServicePipe;
std::string g_portableSidPipe;

void syncSearchPreviewShortcutToHook(const std::string& raw) {
    std::string trimmed = raw;
    while (!trimmed.empty() && trimmed.front() == ' ') trimmed.erase(trimmed.begin());
    while (!trimmed.empty() && trimmed.back() == ' ') trimmed.pop_back();
    if (trimmed.empty()) {
        tools3000::core::KeyboardHook::instance().setSearchPreviewShortcut(tools3000::core::HotkeyDef{});
        return;
    }
    if (const auto parsed = tools3000::core::HotkeyDef::fromString(trimmed); parsed.has_value()) {
        // 严禁抢占系统输入法切换键 Ctrl+Space
        if (parsed->modifiers == tools3000::core::ModKey::Ctrl && parsed->virtualKey == VK_SPACE) {
            tools3000::core::KeyboardHook::instance().setSearchPreviewShortcut(tools3000::core::HotkeyDef{});
            return;
        }
        tools3000::core::KeyboardHook::instance().setSearchPreviewShortcut(*parsed);
        return;
    }
    if (const auto fallback = tools3000::core::HotkeyDef::fromString(
            tools3000::core::kDefaultSearchPreviewShortcut);
        fallback.has_value()) {
        tools3000::core::KeyboardHook::instance().setSearchPreviewShortcut(*fallback);
    }
}
std::string g_searchPipeToken;
std::wstring g_searchClientSid;
bool g_forcePortableService = false;

// 本进程是否亲手拉起过索引服务，用于启动期状态提示。
static std::atomic<bool> g_serviceSpawnedByUs{false};
static std::atomic<bool> g_serviceConfirmedReady{false};
static std::atomic<bool> g_memoryPolicySynced{false};

// 后台 WebView 预载、设置页状态查询和任意搜索 IPC 都不能成为服务启动信号。
// 只有原生 SearchWindow::show() 先发送 windowShown 后，后续请求才允许补拉服务。
static std::atomic<bool> g_searchWindowExplicitlyShown{false};
static std::atomic<bool> g_searchPluginShuttingDown{false};
static std::atomic<bool> g_warmupInFlight{false};
static tools3000::core::ReapableThreadSlot g_warmupWorker;

bool isPipePresentOrBusy(const std::string& pipeName, DWORD waitMs) noexcept {
    if (pipeName.empty()) return false;
    if (WaitNamedPipeA(pipeName.c_str(), waitMs) != FALSE) {
        return true;
    }
    return tools3000::search::isPipeTransientBusyError(GetLastError());
}

std::string resolveActiveSearchPipe(DWORD primaryWaitMs) noexcept {
    if (g_forcePortableService) {
        return isPipePresentOrBusy(g_searchPipe, primaryWaitMs) ? g_searchPipe : std::string{};
    }
    if (isPipePresentOrBusy(g_kernelServicePipe, primaryWaitMs)) {
        return g_kernelServicePipe;
    }
    if (isPipePresentOrBusy(g_portableSidPipe, 1)) {
        return g_portableSidPipe;
    }
    if (isPipePresentOrBusy(g_searchPipe, 1)) {
        return g_searchPipe;
    }
    return {};
}

bool isAnySearchPipeReady(DWORD primaryWaitMs) noexcept {
    return !resolveActiveSearchPipe(primaryWaitMs).empty();
}

std::string expandClientUserEnvUtf8(const std::string& input, std::size_t maxUtf8Bytes) {
    if (input.find('%') == std::string::npos) {
        return input;
    }
    const std::wstring wideInput = tools3000::core::WinUtils::utf8ToWstring(input);
    if (wideInput.empty()) {
        return input;
    }
    constexpr DWORD kMaxExpandedChars = 4096;
    std::vector<wchar_t> buffer(kMaxExpandedChars, L'\0');
    const DWORD charsWritten = ExpandEnvironmentStringsW(wideInput.c_str(), buffer.data(), kMaxExpandedChars);
    if (charsWritten == 0 || charsWritten > kMaxExpandedChars) {
        return input;
    }
    const std::string expanded = tools3000::core::WinUtils::wstringToUtf8(
        std::wstring(buffer.data(), static_cast<std::size_t>(charsWritten - 1)));
    if (expanded.empty() || expanded.size() > maxUtf8Bytes) {
        return input;
    }
    return expanded;
}

bool hasCommandLineFlag(std::wstring_view wanted) {
    int argc = 0;
    LPWSTR* argv = CommandLineToArgvW(GetCommandLineW(), &argc);
    if (!argv) return false;
    struct ArgumentsGuard { LPWSTR* value; ~ArgumentsGuard() { LocalFree(value); } } guard{argv};
    for (int index = 1; index < argc; ++index) {
        if (_wcsicmp(argv[index], std::wstring(wanted).c_str()) == 0) return true;
    }
    return false;
}

std::optional<std::wstring> currentUserSid() {
    HANDLE token = nullptr;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token)) return std::nullopt;
    struct TokenGuard { HANDLE value; ~TokenGuard() { if (value) CloseHandle(value); } } guard{token};

    DWORD bytes = 0;
    GetTokenInformation(token, TokenUser, nullptr, 0, &bytes);
    if (!bytes) return std::nullopt;
    std::vector<std::byte> buffer(bytes);
    if (!GetTokenInformation(token, TokenUser, buffer.data(), bytes, &bytes)) return std::nullopt;
    const auto* user = reinterpret_cast<const TOKEN_USER*>(buffer.data());
    LPWSTR rawSid = nullptr;
    if (!ConvertSidToStringSidW(user->User.Sid, &rawSid) || !rawSid) return std::nullopt;
    std::wstring sid(rawSid);
    LocalFree(rawSid);
    return sid;
}

std::optional<std::string> generatePipeToken() {
    std::array<unsigned char, tools3000::service::pipe_endpoint::TokenHexLength / 2> bytes{};
    if (BCryptGenRandom(nullptr, bytes.data(), static_cast<ULONG>(bytes.size()),
                        BCRYPT_USE_SYSTEM_PREFERRED_RNG) != 0) {
        return std::nullopt;
    }
    static constexpr char hex[] = "0123456789abcdef";
    std::string result;
    result.reserve(bytes.size() * 2);
    for (const unsigned char value : bytes) {
        result.push_back(hex[value >> 4]);
        result.push_back(hex[value & 0x0F]);
    }
    return result;
}

bool initializePipeEndpoint() {
    auto sid = currentUserSid();
    if (!sid) {
        LOG_ERROR("SearchPlugin: 无法取得当前用户 SID，拒绝创建搜索 IPC 端点");
        return false;
    }
    g_forcePortableService = hasCommandLineFlag(L"--force-portable-search-service");
    g_kernelServicePipe = std::string(tools3000::service::pipe_endpoint::KernelAuthPipeName);
    auto sidPipe = tools3000::service::pipe_endpoint::makeUserSidPipeName(*sid);
    if (!sidPipe) {
        LOG_ERROR("SearchPlugin: 无法取得当前用户 SID，拒绝创建搜索 IPC 端点");
        return false;
    }

    auto& config = tools3000::core::ConfigManager::instance();
    std::string token = config.get<std::string>("/search/pipeToken", "");
    if (!tools3000::service::pipe_endpoint::isValidToken(token)) {
        auto generated = generatePipeToken();
        if (!generated) {
            LOG_ERROR("SearchPlugin: 无法安全生成或保存搜索 IPC 端点令牌");
            return false;
        }
        // Best-effort persist for isolated portable test harnesses; production
        // kernel-authenticated & SID endpoints (`HIGH-10`) do not depend on `config.json`!
        (void)config.set("/search/pipeToken", *generated);
        token = std::move(*generated);
    }
    auto pipe = tools3000::service::pipe_endpoint::makePipeName(token);
    if (!pipe) return false;
    g_searchClientSid = std::move(*sid);
    g_portableSidPipe = std::move(*sidPipe);
    g_searchPipeToken = std::move(token);
    g_searchPipe = std::move(*pipe);
    return true;
}

bool finishOverlapped(HANDLE pipe, OVERLAPPED& overlapped, DWORD timeoutMs,
                      DWORD& transferred, DWORD& error) {
    const DWORD stepMs = 100;
    DWORD elapsed = 0;
    while (elapsed < timeoutMs) {
        if (g_searchPluginShuttingDown.load(std::memory_order_relaxed)) {
            error = ERROR_OPERATION_ABORTED;
            CancelIoEx(pipe, &overlapped);
            DWORD ignored = 0;
            GetOverlappedResult(pipe, &overlapped, &ignored, TRUE);
            return false;
        }
        const DWORD waitChunk = (std::min)(stepMs, timeoutMs - elapsed);
        const DWORD wait = WaitForSingleObject(overlapped.hEvent, waitChunk);
        if (wait == WAIT_OBJECT_0) {
            if (GetOverlappedResult(pipe, &overlapped, &transferred, FALSE)) {
                return true;
            }
            error = GetLastError();
            return false;
        }
        if (wait != WAIT_TIMEOUT) {
            error = GetLastError();
            CancelIoEx(pipe, &overlapped);
            DWORD ignored = 0;
            GetOverlappedResult(pipe, &overlapped, &ignored, TRUE);
            return false;
        }
        elapsed += waitChunk;
    }
    error = ERROR_TIMEOUT;
    CancelIoEx(pipe, &overlapped);
    DWORD ignored = 0;
    GetOverlappedResult(pipe, &overlapped, &ignored, TRUE);
    return false;
}

/// 分块的重叠 I/O 收发器，复用同一个事件对象完成一整帧的传输。
class PipeTransfer {
public:
    PipeTransfer() : m_event(CreateEventW(nullptr, TRUE, FALSE, nullptr)) {}
    ~PipeTransfer() { if (m_event) CloseHandle(m_event); }
    PipeTransfer(const PipeTransfer&) = delete;
    PipeTransfer& operator=(const PipeTransfer&) = delete;

    bool valid() const { return m_event != nullptr; }

    bool readExact(HANDLE pipe, char* buffer, size_t bytes, DWORD timeoutMs, DWORD& error) {
        return transfer(pipe, buffer, bytes, timeoutMs, error, false);
    }

    bool writeExact(HANDLE pipe, const char* data, size_t bytes, DWORD timeoutMs, DWORD& error) {
        return transfer(pipe, const_cast<char*>(data), bytes, timeoutMs, error, true);
    }

private:
    static constexpr size_t ChunkBytes = 64 * 1024;

    bool transfer(HANDLE pipe, char* buffer, size_t bytes, DWORD timeoutMs,
                  DWORD& error, bool writing) {
        const ULONGLONG deadline = GetTickCount64() + timeoutMs;
        size_t done = 0;
        while (done < bytes) {
            const ULONGLONG now = GetTickCount64();
            if (now >= deadline) {
                error = ERROR_TIMEOUT;
                return false;
            }
            const DWORD remainMs = static_cast<DWORD>(deadline - now);
            const DWORD want = static_cast<DWORD>((std::min)(bytes - done, ChunkBytes));

            OVERLAPPED overlapped{};
            ResetEvent(m_event);
            overlapped.hEvent = m_event;

            DWORD moved = 0;
            const BOOL ok = writing
                ? WriteFile(pipe, buffer + done, want, &moved, &overlapped)
                : ReadFile(pipe, buffer + done, want, &moved, &overlapped);
            if (!ok) {
                error = GetLastError();
                if (error != ERROR_IO_PENDING ||
                    !finishOverlapped(pipe, overlapped, remainMs, moved, error)) {
                    return false;
                }
            }
            if (moved == 0) {
                error = ERROR_NO_DATA;  // 对端已关闭
                return false;
            }
            done += moved;
        }
        return true;
    }

    HANDLE m_event;
};

enum class ScmEndpointResult {
    Ready,
    AllowPortableFallback,
    Unavailable,
};

tools3000::search::ScmServiceState toScmServiceState(DWORD state) noexcept {
    switch (state) {
        case SERVICE_STOPPED: return tools3000::search::ScmServiceState::Stopped;
        case SERVICE_START_PENDING: return tools3000::search::ScmServiceState::StartPending;
        case SERVICE_RUNNING: return tools3000::search::ScmServiceState::Running;
        case SERVICE_STOP_PENDING: return tools3000::search::ScmServiceState::StopPending;
        default: return tools3000::search::ScmServiceState::Failed;
    }
}

// 等待 SCM 已接受的启动请求完成。服务创建本用户受限端点之前可能需要加载快照或
// 扫描卷，不能用固定数百毫秒猜测失败并再拉起一个便携服务。
ScmEndpointResult startScmServiceAndWait(DWORD& error) {
    error = ERROR_SUCCESS;
    // Lifecycle verification needs to exercise the packaged service binary,
    // independent of any older SCM registration on the developer machine.
    if (hasCommandLineFlag(L"--force-portable-search-service")) {
        return ScmEndpointResult::AllowPortableFallback;
    }
    SC_HANDLE scm = OpenSCManagerW(nullptr, nullptr, SC_MANAGER_CONNECT);
    if (!scm) {
        error = GetLastError();
        return error == ERROR_ACCESS_DENIED ? ScmEndpointResult::AllowPortableFallback
                                            : ScmEndpointResult::Unavailable;
    }
    struct ScmGuard { SC_HANDLE value; ~ScmGuard() { if (value) CloseServiceHandle(value); } } scmGuard{scm};

    SC_HANDLE service = OpenServiceW(scm, L"Tools3000_SearchService",
                                     SERVICE_START | SERVICE_QUERY_STATUS);
    bool canStart = true;
    if (!service) {
        error = GetLastError();
        if (error == ERROR_SERVICE_DOES_NOT_EXIST) {
            return ScmEndpointResult::AllowPortableFallback;
        }
        if (tools3000::search::scmOpenShouldRetryQueryOnly(error)) {
            service = OpenServiceW(scm, L"Tools3000_SearchService", SERVICE_QUERY_STATUS);
            if (!service) {
                error = GetLastError();
                LOG_WARN("SearchPlugin: 无法查询 SCM 搜索服务，回退便携进程, error={}", error);
                return ScmEndpointResult::AllowPortableFallback;
            }
            canStart = false;
            error = ERROR_SUCCESS;
        } else {
            return ScmEndpointResult::Unavailable;
        }
    }
    struct ServiceGuard { SC_HANDLE value; ~ServiceGuard() { if (value) CloseServiceHandle(value); } } serviceGuard{service};

    SERVICE_STATUS_PROCESS status{};
    DWORD bytesNeeded = 0;
    if (!QueryServiceStatusEx(service, SC_STATUS_PROCESS_INFO,
                              reinterpret_cast<LPBYTE>(&status), sizeof(status), &bytesNeeded)) {
        error = GetLastError();
        return canStart ? ScmEndpointResult::Unavailable : ScmEndpointResult::AllowPortableFallback;
    }

    bool startExplicitlyFailed = !canStart;
    bool spawnedInThisCall = false;
    auto action = tools3000::search::decideStartupAction(
        isAnySearchPipeReady(1),
        toScmServiceState(status.dwCurrentState), startExplicitlyFailed);
    if (action == tools3000::search::StartupAction::UseEndpoint) return ScmEndpointResult::Ready;
    if (action == tools3000::search::StartupAction::StartScmService) {
        const std::wstring tokenArg = L"--pipe-token=" +
            tools3000::core::WinUtils::utf8ToWstring(g_searchPipeToken);
        const std::wstring sidArg = L"--client-sid=" + g_searchClientSid;
        const wchar_t* args[] = {tokenArg.c_str(), sidArg.c_str()};
        if (!StartServiceW(service, static_cast<DWORD>(std::size(args)), args)) {
            error = GetLastError();
            // Another Tools3000 process can win the StartService race after our
            // status query. Its SCM service remains the only safe singleton;
            // never turn this specific result into a portable duplicate.
            if (error == ERROR_SERVICE_ALREADY_RUNNING) {
                if (!QueryServiceStatusEx(service, SC_STATUS_PROCESS_INFO,
                                          reinterpret_cast<LPBYTE>(&status), sizeof(status), &bytesNeeded)) {
                    error = GetLastError();
                    return ScmEndpointResult::Unavailable;
                }
                action = tools3000::search::decideStartupAction(
                    isAnySearchPipeReady(1), toScmServiceState(status.dwCurrentState), false);
                if (action == tools3000::search::StartupAction::UseEndpoint) {
                    return ScmEndpointResult::Ready;
                }
                if (action == tools3000::search::StartupAction::WaitForScmEndpoint) {
                    // Continue into the bounded endpoint wait below.
                } else {
                    return ScmEndpointResult::Unavailable;
                }
            } else {
                // A stopped service whose start request was rejected has not
                // become a singleton, so portable mode remains compatible.
                startExplicitlyFailed = true;
                action = tools3000::search::decideStartupAction(false,
                    tools3000::search::ScmServiceState::Stopped, startExplicitlyFailed);
                return action == tools3000::search::StartupAction::AllowPortableFallback
                    ? ScmEndpointResult::AllowPortableFallback : ScmEndpointResult::Unavailable;
            }
        } else {
            spawnedInThisCall = true;
            g_serviceSpawnedByUs.store(true);
            g_serviceConfirmedReady.store(false, std::memory_order_relaxed);
            g_memoryPolicySynced.store(false, std::memory_order_release);
        }
    } else if (action == tools3000::search::StartupAction::AllowPortableFallback) {
        LOG_WARN("SearchPlugin: SCM 无法为本用户启动（无启动权限或服务已停止），回退便携索引进程");
        return ScmEndpointResult::AllowPortableFallback;
    } else if (action != tools3000::search::StartupAction::WaitForScmEndpoint) {
        error = ERROR_SERVICE_NOT_ACTIVE;
        return ScmEndpointResult::Unavailable;
    }

    // Fast-diagnose (`HIGH-10`): If the SCM service was already `SERVICE_RUNNING` prior to this
    // call yet has not published any pipe, cap diagnostic wait at 2.5s instead of hanging 120s.
    const ULONGLONG nowStart = GetTickCount64();
    const bool alreadyRunningAtEntry =
        !spawnedInThisCall && (status.dwCurrentState == SERVICE_RUNNING);
    const ULONGLONG hardDeadline = nowStart + (alreadyRunningAtEntry ? 2'500ull : 30'000ull);
    DWORD previousCheckpoint = status.dwCheckPoint;
    ULONGLONG checkpointDeadline = nowStart + (alreadyRunningAtEntry ? 2'500ull : 10'000ull);
    ULONGLONG runningWithoutPipeSince = (status.dwCurrentState == SERVICE_RUNNING) ? nowStart : 0;
    auto lastKnownState = toScmServiceState(status.dwCurrentState);
    while (GetTickCount64() < hardDeadline) {
        if (g_searchPluginShuttingDown.load(std::memory_order_relaxed)) {
            error = ERROR_OPERATION_ABORTED;
            return ScmEndpointResult::Unavailable;
        }
        const std::string readyPipe = resolveActiveSearchPipe(100);
        if (!readyPipe.empty()) {
            // Quick probe: verify the pipe accepts open (or is legitimately busy with another worker)
            // so ACL/handshake refusal fails fast rather than spinning until timeout (`HIGH-10`).
            const std::wstring widePipe = tools3000::core::WinUtils::utf8ToWstring(readyPipe);
            HANDLE probe = CreateFileW(
                widePipe.c_str(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                nullptr,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                nullptr);
            if (probe != INVALID_HANDLE_VALUE) {
                CloseHandle(probe);
                return ScmEndpointResult::Ready;
            }
            const DWORD probeErr = GetLastError();
            if (tools3000::search::isPipeTransientBusyError(probeErr)) {
                return ScmEndpointResult::Ready;
            }
            if (probeErr == ERROR_ACCESS_DENIED) {
                error = ERROR_ACCESS_DENIED;
                return ScmEndpointResult::Unavailable;
            }
        }
        if (!QueryServiceStatusEx(service, SC_STATUS_PROCESS_INFO,
                                  reinterpret_cast<LPBYTE>(&status), sizeof(status), &bytesNeeded)) {
            error = GetLastError();
            return ScmEndpointResult::Unavailable;
        }
        const auto state = toScmServiceState(status.dwCurrentState);
        lastKnownState = state;
        if (state == tools3000::search::ScmServiceState::Stopped ||
            state == tools3000::search::ScmServiceState::Failed) {
            error = status.dwWin32ExitCode ? status.dwWin32ExitCode : ERROR_SERVICE_NOT_ACTIVE;
            return ScmEndpointResult::AllowPortableFallback;
        }
        if (state == tools3000::search::ScmServiceState::StopPending) {
            error = ERROR_SERVICE_CANNOT_ACCEPT_CTRL;
            return ScmEndpointResult::Unavailable;
        }
        const ULONGLONG loopNow = GetTickCount64();
        if (state == tools3000::search::ScmServiceState::Running) {
            if (runningWithoutPipeSince == 0) {
                runningWithoutPipeSince = loopNow;
            } else if (loopNow - runningWithoutPipeSince >= 3'000ull) {
                // `IPCServerThread` creates pipe listeners BEFORE indexing starts; if `Running`
                // persists >3s without an endpoint, diagnose immediately instead of waiting 120s.
                break;
            }
        }
        // SCM 的 checkpoint 有推进时，按照 WaitHint 延长当前阶段等待；没有推进
        // 则不能无限延长，防止损坏的服务永久占用客户端请求。
        if (state == tools3000::search::ScmServiceState::StartPending &&
            status.dwCheckPoint != previousCheckpoint) {
            previousCheckpoint = status.dwCheckPoint;
            const DWORD waitHint = (std::clamp)(status.dwWaitHint,
                                                static_cast<DWORD>(1'000),
                                                static_cast<DWORD>(15'000));
            checkpointDeadline = (std::min)(hardDeadline, loopNow + waitHint * 2ull);
        } else if (loopNow >= checkpointDeadline) {
            error = ERROR_TIMEOUT;
            return ScmEndpointResult::Unavailable;
        }
        const DWORD sleepMs = (std::clamp)(status.dwWaitHint / 10,
                                            static_cast<DWORD>(50),
                                            static_cast<DWORD>(250));
        Sleep(sleepMs);
    }
    // Since the service publishes the authenticated pipe before indexing, a
    // still-running SCM instance that never creates an accessible endpoint
    // belongs to an incompatible/stale deployment; surface that boundary fast.
    error = tools3000::search::isScmEndpointIdentityConflict(lastKnownState, false, true)
        ? ERROR_NOT_SUPPORTED : ERROR_TIMEOUT;
    return ScmEndpointResult::Unavailable;
}

static bool ensureSearchServiceRunning() {
    if (g_searchPipe.empty()) return false;
    if (isAnySearchPipeReady(100)) {
        return true;
    }

    // 查询走线程池并发执行，若不串行化，多个线程会在服务建好管道之前的空窗期里
    // 各自拉起一个索引进程，每个都会建一份完整索引。
    static std::mutex launchMutex;
    std::lock_guard<std::mutex> launchGuard(launchMutex);

    const std::wstring launchMutexName = g_forcePortableService
        ? (L"Local\\Tools3000SearchLaunch-" +
           tools3000::core::WinUtils::utf8ToWstring(g_searchPipeToken))
        : (L"Local\\Tools3000SearchLaunch-" + g_searchClientSid);
    HANDLE processLaunchMutex = CreateMutexW(nullptr, FALSE, launchMutexName.c_str());
    if (!processLaunchMutex) return false;
    struct LaunchMutexGuard {
        HANDLE value;
        bool locked = false;
        ~LaunchMutexGuard() {
            if (locked) ReleaseMutex(value);
            if (value) CloseHandle(value);
        }
    } processLaunchGuard{processLaunchMutex};
    const DWORD waitResult = WaitForSingleObject(processLaunchMutex, 10'000);
    if (waitResult != WAIT_OBJECT_0 && waitResult != WAIT_ABANDONED) {
        SetLastError(waitResult == WAIT_TIMEOUT ? ERROR_TIMEOUT : GetLastError());
        return false;
    }
    processLaunchGuard.locked = true;

    if (isAnySearchPipeReady(100)) {
        return true;
    }

    DWORD scmError = ERROR_SUCCESS;
    const auto scmResult = startScmServiceAndWait(scmError);
    if (scmResult == ScmEndpointResult::Ready) return true;
    if (scmResult == ScmEndpointResult::Unavailable) {
        SetLastError(scmError);
        LOG_WARN("SearchPlugin: SCM 服务未提供当前用户端点，拒绝启动第二个索引进程, error={}", scmError);
        return false;
    }

    // SCM 明确不存在、无法启动或已停止后，才允许便携进程回退。
    // 统一经 WinUtils::getExeDirectory() 展开受信任物理目录（兼容 Scoop current Junction 且无 MAX_PATH 限制）。
    const std::filesystem::path exeDir = tools3000::core::WinUtils::getExeDirectory();
    std::filesystem::path serviceExe = exeDir / L"Tools3000_Service.exe";
    std::error_code ec;

    if (std::filesystem::exists(serviceExe, ec)) {
        STARTUPINFOW si{sizeof(si)};
        si.dwFlags = STARTF_USESHOWWINDOW;
        si.wShowWindow = SW_HIDE;
        PROCESS_INFORMATION pi{};
        std::wstring cmd = L"\"" + serviceExe.wstring() + L"\" --pipe-token=" +
            tools3000::core::WinUtils::utf8ToWstring(g_searchPipeToken) + L" --client-sid=" + g_searchClientSid;
        if (g_forcePortableService) {
            cmd += L" --portable-isolated";
        }
        const std::filesystem::path appDataDir = tools3000::core::WinUtils::getAppDataDirectory();
        if (!appDataDir.empty()) {
            std::wstring dbDirStr = appDataDir.wstring();
            while (dbDirStr.size() > 3 && (dbDirStr.back() == L'\\' || dbDirStr.back() == L'/')) {
                dbDirStr.pop_back();
            }
            // 防御盘符根目录末尾反斜杠在 CommandLineToArgvW 中转义闭合双引号
            if (!dbDirStr.empty() && dbDirStr.back() == L'\\') {
                dbDirStr.push_back(L'\\');
            }
            cmd += L" --db-dir=\"" + dbDirStr + L"\"";
        }
        if (CreateProcessW(serviceExe.c_str(), cmd.data(), nullptr, nullptr, FALSE,
                           CREATE_NO_WINDOW | DETACHED_PROCESS, nullptr, exeDir.c_str(), &si, &pi)) {
            g_serviceSpawnedByUs.store(true);
            g_serviceConfirmedReady.store(false, std::memory_order_relaxed);
            g_memoryPolicySynced.store(false, std::memory_order_release);
            // 便携模式也遵循“首次搜索后常驻”：不把索引进程加入
            // 主程序的 KILL_ON_JOB_CLOSE Job，使 Tools3000 关闭后它仍可服务。
            if (pi.hProcess) CloseHandle(pi.hProcess);
            if (pi.hThread) CloseHandle(pi.hThread);
        } else {
            // Preserve the launch failure. WaitNamedPipe below has its own error
            // path and must not hide a malformed executable/ACL/creation error.
            const DWORD launchError = GetLastError();
            SetLastError(launchError);
            return false;
        }
    } else {
        const DWORD missingServiceError = ec ? static_cast<DWORD>(ec.value()) : ERROR_FILE_NOT_FOUND;
        SetLastError(missingServiceError);
        return false;
    }

    if (isAnySearchPipeReady(3000)) return true;
    const DWORD pipeWaitError = GetLastError();
    SetLastError(pipeWaitError);
    return false;
}

struct PooledPipeConnection {
    std::string endpoint;
    HANDLE pipe = INVALID_HANDLE_VALUE;
    std::unique_ptr<PipeTransfer> transfer;
    ULONGLONG lastUsedTick = 0;

    PooledPipeConnection() = default;
    PooledPipeConnection(const PooledPipeConnection&) = delete;
    PooledPipeConnection& operator=(const PooledPipeConnection&) = delete;

    PooledPipeConnection(PooledPipeConnection&& other) noexcept
        : endpoint(std::move(other.endpoint)),
          pipe(other.pipe),
          transfer(std::move(other.transfer)),
          lastUsedTick(other.lastUsedTick) {
        other.pipe = INVALID_HANDLE_VALUE;
    }

    PooledPipeConnection& operator=(PooledPipeConnection&& other) noexcept {
        if (this != &other) {
            close();
            endpoint = std::move(other.endpoint);
            pipe = other.pipe;
            transfer = std::move(other.transfer);
            lastUsedTick = other.lastUsedTick;
            other.pipe = INVALID_HANDLE_VALUE;
        }
        return *this;
    }

    ~PooledPipeConnection() { close(); }

    bool isOpen() const noexcept {
        return pipe != INVALID_HANDLE_VALUE && transfer && transfer->valid();
    }

    void close() noexcept {
        if (pipe != INVALID_HANDLE_VALUE) {
            CancelIo(pipe);
            CloseHandle(pipe);
            pipe = INVALID_HANDLE_VALUE;
        }
        transfer.reset();
        endpoint.clear();
        lastUsedTick = 0;
    }
};

constexpr std::size_t kMaxPooledPipes = 4;
constexpr ULONGLONG kMaxPooledPipeIdleMs = 45'000ull;

std::mutex g_pipePoolMutex;
std::vector<PooledPipeConnection> g_pipePool;

void closeAllPooledPipes() noexcept {
    std::vector<PooledPipeConnection> drained;
    {
        std::lock_guard<std::mutex> lock(g_pipePoolMutex);
        drained = std::move(g_pipePool);
        g_pipePool.clear();
    }
    for (auto& conn : drained) {
        conn.close();
    }
}

std::optional<PooledPipeConnection> checkoutAnyPooledPipe() {
    const ULONGLONG now = GetTickCount64();
    std::vector<PooledPipeConnection> expired;
    std::optional<PooledPipeConnection> chosen;
    {
        std::lock_guard<std::mutex> lock(g_pipePoolMutex);
        auto it = g_pipePool.begin();
        while (it != g_pipePool.end()) {
            if (!it->isOpen() || (now > it->lastUsedTick && (now - it->lastUsedTick) >= kMaxPooledPipeIdleMs)) {
                expired.push_back(std::move(*it));
                it = g_pipePool.erase(it);
            } else {
                ++it;
            }
        }
        if (!g_pipePool.empty()) {
            chosen = std::move(g_pipePool.back());
            g_pipePool.pop_back();
        }
    }
    return chosen;
}

void checkinPooledPipe(PooledPipeConnection&& conn) {
    if (g_searchPluginShuttingDown.load(std::memory_order_relaxed) || !conn.isOpen()) {
        conn.close();
        return;
    }
    conn.lastUsedTick = GetTickCount64();
    std::optional<PooledPipeConnection> evicted;
    {
        std::lock_guard<std::mutex> lock(g_pipePoolMutex);
        if (g_searchPluginShuttingDown.load(std::memory_order_relaxed)) {
            evicted = std::move(conn);
        } else {
            if (g_pipePool.size() >= kMaxPooledPipes) {
                evicted = std::move(g_pipePool.front());
                g_pipePool.erase(g_pipePool.begin());
            }
            g_pipePool.push_back(std::move(conn));
        }
    }
}

bool isBrokenPipeReconnectableError(DWORD err) noexcept {
    return err == ERROR_BROKEN_PIPE ||
           err == ERROR_PIPE_NOT_CONNECTED ||
           err == ERROR_NO_DATA ||
           err == ERROR_BAD_PIPE ||
           err == ERROR_INVALID_HANDLE;
}

std::optional<PooledPipeConnection> openFreshPipeConnection(
    bool autoStart,
    bool mayStart,
    DWORD& error
) {
    std::string activePipe = resolveActiveSearchPipe(mayStart ? 200 : 1);
    if (activePipe.empty()) {
        if (!mayStart) {
            error = ERROR_SERVICE_NOT_ACTIVE;
            return std::nullopt;
        }
        // 若后台异步 warmup 正在拉起冷启动服务且管道尚未发布，立即返回 TIMEOUT 转为 starting，
        // 避免首个 search.query 被 launchMutex 阻塞数十秒触发 MessageBridge 30s 超时报错
        if (g_warmupInFlight.load(std::memory_order_acquire)) {
            activePipe = resolveActiveSearchPipe(250);
            if (activePipe.empty()) {
                error = ERROR_TIMEOUT;
                return std::nullopt;
            }
        } else {
            if (!ensureSearchServiceRunning()) {
                error = GetLastError();
                return std::nullopt;
            }
            activePipe = resolveActiveSearchPipe(1000);
            if (activePipe.empty()) {
                error = ERROR_FILE_NOT_FOUND;
                return std::nullopt;
            }
        }
    }

    const DWORD connectBudgetMs = autoStart ? 4500 : 2000;
    const ULONGLONG connectDeadline = GetTickCount64() + connectBudgetMs;
    HANDLE pipe = INVALID_HANDLE_VALUE;
    DWORD connectError = ERROR_SUCCESS;
    while (!g_searchPluginShuttingDown.load(std::memory_order_relaxed)) {
        const std::wstring widePipe = tools3000::core::WinUtils::utf8ToWstring(activePipe);
        pipe = CreateFileW(widePipe.c_str(), GENERIC_READ | GENERIC_WRITE, 0, nullptr,
                           OPEN_EXISTING, FILE_FLAG_OVERLAPPED, nullptr);
        if (pipe != INVALID_HANDLE_VALUE) {
            break;
        }
        connectError = GetLastError();
        if (connectError == ERROR_FILE_NOT_FOUND) {
            const std::string refreshed = resolveActiveSearchPipe(50);
            if (!refreshed.empty() && refreshed != activePipe) {
                activePipe = refreshed;
                continue;
            }
            break;
        }
        if (connectError != ERROR_PIPE_BUSY) {
            break;
        }
        const ULONGLONG now = GetTickCount64();
        if (now >= connectDeadline) {
            break;
        }
        const DWORD waitSlice = static_cast<DWORD>((std::min<ULONGLONG>)(connectDeadline - now, 400));
        if (!WaitNamedPipeA(activePipe.c_str(), waitSlice)) {
            const DWORD waitErr = GetLastError();
            if (!tools3000::search::isPipeTransientBusyError(waitErr)) {
                connectError = waitErr;
                break;
            }
            Sleep(15);
        }
    }
    if (pipe == INVALID_HANDLE_VALUE) {
        error = connectError != ERROR_SUCCESS ? connectError : GetLastError();
        return std::nullopt;
    }

    PooledPipeConnection conn;
    conn.endpoint = std::move(activePipe);
    conn.pipe = pipe;
    conn.transfer = std::make_unique<PipeTransfer>();
    if (!conn.transfer->valid()) {
        error = GetLastError();
        conn.close();
        return std::nullopt;
    }
    conn.lastUsedTick = GetTickCount64();
    return conn;
}

// autoStart 为 false 时，服务没在跑就直接放弃本次调用。历史记录、数据库统计这类
// 辅助数据会在搜索窗 WebView 预热完成的瞬间被前端拉一遍，若允许它们拉起服务，
// 用户从没按过搜索热键也会在开机时凭空多出几百 MB 的索引进程。
std::optional<std::string> querySearchService(const std::string& query, DWORD& error,
                                              bool autoStart = true, DWORD timeoutMs = 120000,
                                              bool allowExternalDemandStart = false) {
    error = ERROR_SUCCESS;
    if (g_searchPipe.empty()) {
        error = ERROR_ACCESS_DENIED;
        return std::nullopt;
    }

    namespace frame = tools3000::service::pipe;
    if (!frame::fitsInFrame(query.size(), frame::MaxRequestBytes)) {
        error = ERROR_INVALID_PARAMETER;
        return std::nullopt;
    }

    const bool mayStart = autoStart && (allowExternalDemandStart || g_searchWindowExplicitlyShown.load());
    const auto requestHeader = frame::encodeFrameHeader(static_cast<uint32_t>(query.size()));

    for (int attempt = 0; attempt < 2; ++attempt) {
        bool fromPool = false;
        std::optional<PooledPipeConnection> connOpt;
        if (attempt == 0) {
            connOpt = checkoutAnyPooledPipe();
            fromPool = connOpt.has_value();
        }
        if (!connOpt) {
            connOpt = openFreshPipeConnection(autoStart, mayStart, error);
            if (!connOpt) {
                return std::nullopt;
            }
        }

        auto& conn = *connOpt;
        if (!conn.transfer->writeExact(conn.pipe, requestHeader.data(), requestHeader.size(), 3000, error) ||
            !conn.transfer->writeExact(conn.pipe, query.data(), query.size(), 3000, error)) {
            conn.close();
            if (fromPool && isBrokenPipeReconnectableError(error)) {
                error = ERROR_SUCCESS;
                continue;
            }
            return std::nullopt;
        }

        // 帧头到达即表示服务端已完成计算，因此这一步承担查询本身的等待时间 (内容搜索支持最高 30 分钟)。
        char responseHeader[frame::HeaderSize] = {};
        if (!conn.transfer->readExact(conn.pipe, responseHeader, sizeof(responseHeader), timeoutMs, error)) {
            conn.close();
            if (fromPool && isBrokenPipeReconnectableError(error)) {
                error = ERROR_SUCCESS;
                continue;
            }
            return std::nullopt;
        }

        uint32_t responseBytes = 0;
        if (!frame::decodeFrameHeader(responseHeader, responseBytes)) {
            conn.close();
            error = ERROR_INVALID_DATA;
            return std::nullopt;
        }

        std::string response(responseBytes, '\0');
        if (!conn.transfer->readExact(conn.pipe, response.data(), responseBytes, timeoutMs, error)) {
            conn.close();
            return std::nullopt;
        }

        checkinPooledPipe(std::move(conn));
        return response;
    }
    return std::nullopt;
}

struct SearchMemoryPolicyConfig {
    std::string memoryMode = "idle_trim";
    int idleTrimMinutes = 2;
    int idleStopMinutes = 30;
    bool stopServiceOnExit = false;
};

std::string normalizeMemoryModeString(const std::string& raw) {
    if (raw == "full_resident" || raw == "idle_trim" || raw == "idle_stop") {
        return raw;
    }
    return "idle_trim";
}

int clampIdleTrimMinutesValue(int minutes) noexcept {
    return (std::clamp)(minutes, 1, 240);
}

int clampIdleStopMinutesValue(int minutes) noexcept {
    return (std::clamp)(minutes, 1, 1440);
}

SearchMemoryPolicyConfig readMemoryPolicyFromConfig() {
    auto& cfg = tools3000::core::ConfigManager::instance();
    SearchMemoryPolicyConfig out;
    out.memoryMode = normalizeMemoryModeString(cfg.get<std::string>("/search/memoryMode", "idle_trim"));
    out.idleTrimMinutes = clampIdleTrimMinutesValue(cfg.get<int>("/search/idleTrimMinutes", 2));
    out.idleStopMinutes = clampIdleStopMinutesValue(cfg.get<int>("/search/idleStopMinutes", 30));
    out.stopServiceOnExit = cfg.get<bool>("/search/stopServiceOnExit", false);
    return out;
}

/// 仅在搜索服务已在线时向其发送平滑停服指令并有限短等待退出；服务未运行时严格 0 唤醒、0 触碰。
bool stopRunningSearchServiceGracefullyForExit(DWORD pipeTimeoutMs = 2500, DWORD waitClosedMs = 1200) {
    if (g_searchPipe.empty() || !isAnySearchPipeReady(1)) {
        return false;
    }
    DWORD stopErr = ERROR_SUCCESS;
    (void)querySearchService(
        R"({"action":"shutdown","saveSnapshot":true})", stopErr, /*autoStart=*/false, pipeTimeoutMs);
    closeAllPooledPipes();
    g_serviceConfirmedReady.store(false, std::memory_order_release);
    g_serviceSpawnedByUs.store(false, std::memory_order_release);
    g_memoryPolicySynced.store(false, std::memory_order_release);

    constexpr DWORD kStepMs = 60;
    bool pipeClosed = false;
    for (DWORD waited = 0; waited < waitClosedMs; waited += kStepMs) {
        if (!isAnySearchPipeReady(1)) {
            pipeClosed = true;
            break;
        }
        Sleep(kStepMs);
    }
    LOG_INFO("SearchPlugin: requested graceful search service stop on app exit (pipeClosed={}, err={})",
             pipeClosed, stopErr);
    return true;
}

bool isPreferChineseLanguageFromConfig() {
    const auto lang = tools3000::core::UiI18n::getEffectiveLanguage();
    return lang == tools3000::core::UiLanguage::ZhCN ||
           lang == tools3000::core::UiLanguage::ZhTW;
}

bool pushMemoryPolicyToRunningService(bool force);

tools3000::search::FolderIndexBridgeCallbacks makeFolderIndexBridgeCallbacks() {
    return tools3000::search::FolderIndexBridgeCallbacks{
        []() { return g_searchPluginShuttingDown.load(std::memory_order_acquire); },
        []() { return !g_searchPipe.empty() && isAnySearchPipeReady(1); },
        []() {
            g_searchWindowExplicitlyShown.store(true, std::memory_order_release);
            if (!ensureSearchServiceRunning()) return false;
            (void)pushMemoryPolicyToRunningService(false);
            return true;
        },
        [](const std::string& payload, DWORD timeoutMs) -> std::optional<std::string> {
            DWORD err = ERROR_SUCCESS;
            return querySearchService(payload, err, /*autoStart=*/false, timeoutMs);
        }
    };
}

// 严格遵守 DEMAND_START：绝不拉起未运行的服务，仅向当前已在线服务推送策略。
bool pushMemoryPolicyToRunningService(bool force) {
    if (g_searchPipe.empty() || !isAnySearchPipeReady(1)) return false;
    if (!force && g_memoryPolicySynced.load(std::memory_order_acquire)) return true;
    const auto policy = readMemoryPolicyFromConfig();
    nlohmann::json req = {{"action", "updateMemoryPolicy"}, {"memoryMode", policy.memoryMode},
                          {"idleTrimMinutes", policy.idleTrimMinutes}, {"idleStopMinutes", policy.idleStopMinutes}};
    DWORD err = ERROR_SUCCESS;
    auto resp = querySearchService(req.dump(), err, /*autoStart=*/false, 2000);
    if (!resp || resp->empty()) return false;
    // 以用户配置为单一事实源，启动/建连时即使未显式配置也推送空列表以清除服务侧残留排除项
    (void)tools3000::search::pushIndexExcludeDrivesToRunningService(/*onlyIfConfigured=*/false, makeFolderIndexBridgeCallbacks());
    g_memoryPolicySynced.store(true, std::memory_order_release);
    return true;
}

bool isNonFileLauncherUri(std::string_view path) noexcept {
    if (path.size() >= 6 &&
        (path[0] == 'c' || path[0] == 'C') &&
        (path[1] == 'm' || path[1] == 'M') &&
        (path[2] == 'd' || path[2] == 'D') &&
        path[3] == ':' && path[4] == '/' && path[5] == '/') {
        return true;
    }
    return tools3000::search::BrowserBookmarkIndex::isSafeHttpUrl(path);
}

using tools3000::search::normalizeFormatListJson;
using tools3000::search::normalizeExcludedPathListJson;
using tools3000::search::normalizeSingleExcludedFilePattern;
using tools3000::search::normalizeExcludedFilePatternListJson;
using tools3000::search::encodeFileExclusionRuleForMatcher;
using tools3000::search::getCustomExcludedFilePatternsFromConfig;
using tools3000::search::getCustomExcludedPathsFromConfig;
using tools3000::search::getCustomContentExtsFromConfig;
using tools3000::search::getDisabledContentExtsFromConfig;
using tools3000::search::getDialogPriorityPathsFromConfig;

static std::vector<std::string> normalizeHiddenCategoriesJson(const nlohmann::json& raw) {
    std::vector<std::string> out;
    if (!raw.is_array()) return out;
    std::unordered_set<std::string> seen;
    for (const auto& item : raw) {
        if (!item.is_string() || out.size() >= 32) continue;
        std::string s = item.get<std::string>();
        while (!s.empty() && std::isspace(static_cast<unsigned char>(s.front()))) s.erase(s.begin());
        while (!s.empty() && std::isspace(static_cast<unsigned char>(s.back()))) s.pop_back();
        s = tools3000::core::WinUtils::toLower(s);
        if (s.empty() || s == "all") continue;
        if (seen.insert(s).second) out.push_back(std::move(s));
    }
    return out;
}

static std::string normalizeEmptyQueryModeStr(std::string_view raw) {
    std::string s = tools3000::core::WinUtils::toLower(std::string(raw));
    if (s == "quick_launch" || s == "all_files" || s == "recent") return s;
    return {};
}

static bool readExcludeSystemMetadataFromConfig() {
    auto& cfg = tools3000::core::ConfigManager::instance();
    if (cfg.has("/search/excludeSystemMetadata")) {
        return cfg.get<bool>("/search/excludeSystemMetadata", true);
    }
    const auto uiPrefs = cfg.get<nlohmann::json>("/search/uiPreferences", nlohmann::json::object());
    if (uiPrefs.is_object() && uiPrefs.contains("excludeSystemMetadata") &&
        uiPrefs["excludeSystemMetadata"].is_boolean()) {
        return uiPrefs["excludeSystemMetadata"].get<bool>();
    }
    return true;
}

static std::vector<std::string> buildEffectiveSearchExcludes(
    const nlohmann::json& req, const std::string& query) {
    std::vector<std::string> merged;
    std::unordered_set<std::string> seenLower;
    const auto appendExclude = [&](const std::string& rawItem) {
        const std::string expanded = expandClientUserEnvUtf8(
            rawItem, tools3000::service::search_limits::MaxExcludeUtf8Bytes);
        if (expanded.empty() || expanded.size() > tools3000::service::search_limits::MaxExcludeUtf8Bytes) return;
        std::string key = expanded;
        std::replace(key.begin(), key.end(), '/', '\\');
        while (key.size() > 3 && key.back() == '\\') key.pop_back();
        std::transform(key.begin(), key.end(), key.begin(),
                       [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
        if (seenLower.insert(key).second &&
            merged.size() < tools3000::service::search_limits::MaxExcludeItems) {
            merged.push_back(expanded);
        }
    };
    if (req.contains("excludes") && req["excludes"].is_array()) {
        for (const auto& exItem : req["excludes"]) {
            if (exItem.is_string()) appendExclude(exItem.get<std::string>());
        }
    }
    for (const auto& customPath : getCustomExcludedPathsFromConfig()) appendExclude(customPath);
    for (const auto& fileRule : getCustomExcludedFilePatternsFromConfig()) {
        appendExclude(encodeFileExclusionRuleForMatcher(fileRule));
    }
    const bool excludeSysMeta =
        (req.contains("excludeSystemMetadata") && req["excludeSystemMetadata"].is_boolean())
            ? req["excludeSystemMetadata"].get<bool>()
            : readExcludeSystemMetadataFromConfig();
    if (excludeSysMeta && !tools3000::search::queryRequestsDollarMetadata(query)) {
        // 默认屏蔽 $* NTFS 系统元数据文件与元数据目录（显式搜 $Txf / $RmMetadata 时自动放行）
        static constexpr std::array<const char*, 24> kNtfsSystemMetadataExcludes = {
            "$*", "$RmMetadata", "$TxfLog", "$Txf", "$Tops", "$Extend",
            "$MFT", "$MFTMirr", "$LogFile", "$Volume", "$AttrDef", "$Bitmap",
            "$Boot", "$BadClus", "$Secure", "$UpCase", "$UsnJrnl", "$Quota",
            "$ObjId", "$Reparse", "$Recycle.Bin", "$WinREAgent", "$SysReset", "$GetCurrent"
        };
        for (const char* pat : kNtfsSystemMetadataExcludes) appendExclude(pat);
    }
    return merged;
}

static void applySearchQueryConfigDefaults(nlohmann::json& req) {
    auto& cfg = tools3000::core::ConfigManager::instance();
    if (!req.contains("pinyinEnabled") || !req["pinyinEnabled"].is_boolean()) {
        req["pinyinEnabled"] = tools3000::search::resolveEffectivePinyinEnabled(cfg);
    }
    if (!req.contains("matchPath") || !req["matchPath"].is_boolean()) {
        req["matchPath"] = cfg.get<bool>("/search/matchPath", false);
    }
    if (!req.contains("caseSensitive") || !req["caseSensitive"].is_boolean()) {
        req["caseSensitive"] = cfg.get<bool>("/search/caseSensitive", false);
    }
    if (!req.contains("excludeHidden") || !req["excludeHidden"].is_boolean()) {
        req["excludeHidden"] = cfg.get<bool>("/search/excludeHidden", false);
    }
    if (!req.contains("excludeSystem") || !req["excludeSystem"].is_boolean()) {
        req["excludeSystem"] = cfg.get<bool>("/search/excludeSystem", false);
    }
}

static tools3000::search::RankingProfile parseRankingProfileWithAliases(std::string_view raw) noexcept {
    const std::string low = tools3000::core::WinUtils::toLower(std::string(raw));
    if (low == "files") return tools3000::search::RankingProfile::FilesFirst;
    if (low == "launcher") return tools3000::search::RankingProfile::BalancedFrecency;
    if (low == "knowledge") return tools3000::search::RankingProfile::LauncherFirst;
    return tools3000::search::parseRankingProfile(raw);
}

/// 单一事实源：融合进程内离线应用 / 系统命令 / 工作区 / 浏览器书签与可选服务端文件列表。
static std::vector<std::string> normalizeStringListJson(const nlohmann::json& raw, size_t maxItems = 64) {
    std::vector<std::string> out;
    if (!raw.is_array()) return out;
    std::unordered_set<std::string> seenLower;
    for (const auto& item : raw) {
        if (!item.is_string() || out.size() >= maxItems) continue;
        std::string s = item.get<std::string>();
        while (!s.empty() && std::isspace(static_cast<unsigned char>(s.front()))) s.erase(s.begin());
        while (!s.empty() && std::isspace(static_cast<unsigned char>(s.back()))) s.pop_back();
        if (s.empty()) continue;
        const std::string low = tools3000::core::WinUtils::toLower(s);
        if (seenLower.insert(low).second) {
            out.push_back(std::move(s));
        }
    }
    return out;
}

static tools3000::search::BookmarkFilterConfig readBookmarkFilterFromConfig() {
    auto& cfg = tools3000::core::ConfigManager::instance();
    tools3000::search::BookmarkFilterConfig filter;
    filter.excludedBrowsers = normalizeStringListJson(
        cfg.get<nlohmann::json>("/search/excludedBookmarkBrowsers", nlohmann::json::array()), 32);
    filter.excludedFolders = normalizeStringListJson(
        cfg.get<nlohmann::json>("/search/excludedBookmarkFolders", nlohmann::json::array()), 64);
    return filter;
}

static std::optional<nlohmann::json> tryRunExplicitOfflineQuery(
    const std::string& query, const nlohmann::json& params, size_t offlineLimit, bool allowEmpty) {
    if (query.empty() && !allowEmpty) return std::nullopt;
    const auto bmParsed = tools3000::search::BrowserBookmarkIndex::parseBookmarkQuery(query);
    if (bmParsed.isExplicitBookmarkQuery) {
        const auto bmFilter = readBookmarkFilterFromConfig();
        auto bmResults = tools3000::search::BrowserBookmarkIndex::instance().searchLocalBookmarks(
            bmParsed.cleanQuery, offlineLimit, 1, &bmFilter);
        tools3000::search::LauncherFrecencyStore::instance().applyToResults(bmResults);
        if (bmResults.is_array() && bmResults.size() > 1) {
            std::stable_sort(bmResults.begin(), bmResults.end(), [](const nlohmann::json& a, const nlohmann::json& b) {
                const double fa = a.value("frecencyScore", 0.0), fb = b.value("frecencyScore", 0.0);
                return fa != fb ? (fa > fb) : (a.value("matchRank", 0) > b.value("matchRank", 0));
            });
        }
        return bmResults;
    }
    const auto cmdParsed = tools3000::search::SystemCommandCatalog::parseCommandQuery(query);
    if (cmdParsed.isExplicitCommandQuery) {
        const size_t cmdLimit = (std::min<size_t>)(200u, (std::max<size_t>)(offlineLimit, 50u));
        auto cmdResults = tools3000::search::SystemCommandCatalog::searchCommandsToJson(
            cmdParsed.cleanQuery, cmdLimit, /*allowEmptyQuery=*/true,
            isPreferChineseLanguageFromConfig(), cmdParsed.settingsOnly);
        tools3000::search::LauncherFrecencyStore::instance().applyToResults(cmdResults);
        tools3000::search::FusionOptions opts;
        opts.profile = tools3000::search::RankingProfile::LauncherFirst;
        opts.maxTotalResults = cmdLimit;
        return tools3000::search::fuseSearchResults(
            nlohmann::json::array(), nlohmann::json::array(), cmdResults, nlohmann::json::array(), opts);
    }
    const auto appParsed = tools3000::search::InstalledAppIndex::parseAppQuery(query);
    if (appParsed.isExplicitAppQuery) {
        auto appResults = tools3000::search::InstalledAppIndex::instance().searchLocalApps(
            appParsed.cleanQuery, offlineLimit, /*allowEmptyQuery=*/true);
        nlohmann::json cmdResults = appParsed.cleanQuery.empty()
            ? nlohmann::json::array()
            : tools3000::search::SystemCommandCatalog::searchCommandsToJson(
                  appParsed.cleanQuery, 12u, /*allowEmptyQuery=*/false, isPreferChineseLanguageFromConfig());
        auto& frecencyStore = tools3000::search::LauncherFrecencyStore::instance();
        frecencyStore.applyToResults(appResults);
        frecencyStore.applyToResults(cmdResults);
        tools3000::search::FusionOptions opts;
        opts.profile = tools3000::search::RankingProfile::LauncherFirst;
        opts.maxTotalResults = offlineLimit;
        return tools3000::search::fuseSearchResults(
            nlohmann::json::array(), appResults, cmdResults, nlohmann::json::array(), opts);
    }
    const bool hasFolderScope = params.contains("folderScope") && params["folderScope"].is_string() &&
        !params["folderScope"].get_ref<const std::string&>().empty();
    const auto scParsed = tools3000::search::InstalledAppIndex::parseShortcutQuery(query);
    if (scParsed.isExplicitShortcutQuery && !hasFolderScope && (g_searchPipe.empty() || !isAnySearchPipeReady(1))) {
        auto scResults = tools3000::search::InstalledAppIndex::instance().searchLocalShortcuts(
            scParsed.cleanQuery, offlineLimit, /*allowEmptyQuery=*/true);
        tools3000::search::LauncherFrecencyStore::instance().applyToResults(scResults);
        tools3000::search::FusionOptions opts;
        opts.profile = tools3000::search::RankingProfile::LauncherFirst;
        opts.maxTotalResults = offlineLimit;
        return tools3000::search::fuseSearchResults(
            nlohmann::json::array(), nlohmann::json::array(), nlohmann::json::array(),
            nlohmann::json::array(), opts, scResults);
    }
    return std::nullopt;
}

static std::vector<std::string> readResultTypeOrderFromConfig() {
    auto& cfg = tools3000::core::ConfigManager::instance();
    const auto raw = cfg.get<nlohmann::json>("/search/resultTypeOrder", nlohmann::json::array());
    if (raw.is_array() && !raw.empty()) {
        return tools3000::search::normalizeResultTypeOrder(raw);
    }
    const auto profile = tools3000::search::parseRankingProfile(
        cfg.get<std::string>("/search/rankingProfile", "balanced_frecency"));
    return tools3000::search::defaultResultTypeOrderForProfile(profile);
}

static std::vector<std::string> readDisabledResultTypesFromConfig() {
    auto& cfg = tools3000::core::ConfigManager::instance();
    const auto raw = cfg.get<nlohmann::json>("/search/disabledResultTypes", nlohmann::json::array());
    return tools3000::search::normalizeDisabledResultTypes(raw);
}

static std::string computeFolderFileOrderFromTypeOrder(const std::vector<std::string>& order) {
    size_t folderIdx = order.size();
    size_t fileIdx = order.size();
    for (size_t i = 0; i < order.size(); ++i) {
        if (order[i] == "folder" && folderIdx == order.size()) folderIdx = i;
        if (order[i] == "file" && fileIdx == order.size()) fileIdx = i;
    }
    if (folderIdx < fileIdx) return "folders_first";
    if (fileIdx < folderIdx) return "files_first";
    return "mixed";
}

static bool isSafeWebSearchUrlTemplate(const std::string& tmpl) {
    if (tmpl.empty() || tmpl.size() > 512) return false;
    const std::string low = tools3000::core::WinUtils::toLower(tmpl);
    const bool okScheme = (low.rfind("https://", 0) == 0 || low.rfind("http://", 0) == 0);
    if (!okScheme) return false;
    return tmpl.find("{query}") != std::string::npos || tmpl.find("%s") != std::string::npos;
}

static nlohmann::json defaultWebSearchConfigJson() {
    return {
        {"enabled", true},
        {"defaultEngineId", "bing"},
        {"showInResults", true},
        {"engines", nlohmann::json::array({
            {{"id", "bing"}, {"name", "Bing"}, {"keyword", "bi"}, {"urlTemplate", "https://www.bing.com/search?q={query}"}, {"enabled", true}, {"builtin", true}},
            {{"id", "baidu"}, {"name", "\xE7\x99\xBE\xE5\xBA\xA6"}, {"keyword", "bd"}, {"urlTemplate", "https://www.baidu.com/s?wd={query}"}, {"enabled", true}, {"builtin", true}},
            {{"id", "google"}, {"name", "Google"}, {"keyword", "g"}, {"urlTemplate", "https://www.google.com/search?q={query}"}, {"enabled", true}, {"builtin", true}},
            {{"id", "ddg"}, {"name", "DuckDuckGo"}, {"keyword", "ddg"}, {"urlTemplate", "https://duckduckgo.com/?q={query}"}, {"enabled", true}, {"builtin", true}},
            {{"id", "github"}, {"name", "GitHub"}, {"keyword", "gh"}, {"urlTemplate", "https://github.com/search?q={query}"}, {"enabled", true}, {"builtin", true}},
            {{"id", "stackoverflow"}, {"name", "Stack Overflow"}, {"keyword", "so"}, {"urlTemplate", "https://stackoverflow.com/search?q={query}"}, {"enabled", true}, {"builtin", true}},
            {{"id", "mdn"}, {"name", "MDN"}, {"keyword", "mdn"}, {"urlTemplate", "https://developer.mozilla.org/zh-CN/search?q={query}"}, {"enabled", true}, {"builtin", true}},
            {{"id", "zhihu"}, {"name", "\xE7\x9F\xA5\xE4\xB9\x8E"}, {"keyword", "zh"}, {"urlTemplate", "https://www.zhihu.com/search?type=content&q={query}"}, {"enabled", true}, {"builtin", true}},
            {{"id", "bilibili"}, {"name", "Bilibili"}, {"keyword", "bl"}, {"urlTemplate", "https://search.bilibili.com/all?keyword={query}"}, {"enabled", true}, {"builtin", true}},
            {{"id", "wikipedia"}, {"name", "\xE7\xBB\xB4\xE5\x9F\xBA\xE7\x99\xBE\xE7\xA7\x91"}, {"keyword", "wiki"}, {"urlTemplate", "https://zh.wikipedia.org/w/index.php?search={query}"}, {"enabled", true}, {"builtin", true}},
            {{"id", "xiaohongshu"}, {"name", "\xE5\xB0\x8F\xE7\xBA\xA2\xE4\xB9\xA6"}, {"keyword", "xhs"}, {"urlTemplate", "https://www.xiaohongshu.com/search_result?keyword={query}"}, {"enabled", true}, {"builtin", true}},
            {{"id", "jd"}, {"name", "\xE4\xBA\xAC\xE4\xB8\x9C"}, {"keyword", "jd"}, {"urlTemplate", "https://search.jd.com/Search?keyword={query}"}, {"enabled", true}, {"builtin", true}},
            {{"id", "taobao"}, {"name", "\xE6\xB7\x98\xE5\xAE\x9D"}, {"keyword", "tb"}, {"urlTemplate", "https://s.taobao.com/search?q={query}"}, {"enabled", true}, {"builtin", true}},
        })}
    };
}

static nlohmann::json sanitizeWebSearchConfigJson(const nlohmann::json& raw) {
    nlohmann::json base = defaultWebSearchConfigJson();
    if (!raw.is_object()) return base;

    const bool enabled = raw.value("enabled", true);
    const bool showInResults = raw.value("showInResults", true);
    std::string defaultId = raw.value("defaultEngineId", std::string("bing"));
    while (!defaultId.empty() && std::isspace(static_cast<unsigned char>(defaultId.front()))) defaultId.erase(defaultId.begin());
    while (!defaultId.empty() && std::isspace(static_cast<unsigned char>(defaultId.back()))) defaultId.pop_back();

    nlohmann::json cleanEngines = nlohmann::json::array();
    if (raw.contains("engines") && raw["engines"].is_array()) {
        std::unordered_set<std::string> seenIds;
        for (const auto& eng : raw["engines"]) {
            if (!eng.is_object() || cleanEngines.size() >= 48) continue;
            std::string id = eng.value("id", std::string{});
            std::string name = eng.value("name", std::string{});
            std::string keyword = eng.value("keyword", std::string{});
            std::string urlTemplate = eng.value("urlTemplate", std::string{});
            const auto trimStr = [](std::string& s) {
                while (!s.empty() && std::isspace(static_cast<unsigned char>(s.front()))) s.erase(s.begin());
                while (!s.empty() && std::isspace(static_cast<unsigned char>(s.back()))) s.pop_back();
            };
            trimStr(id);
            trimStr(name);
            trimStr(keyword);
            trimStr(urlTemplate);
            if (id.empty() || name.empty() || !isSafeWebSearchUrlTemplate(urlTemplate)) continue;
            if (id.size() > 64) id.resize(64);
            if (name.size() > 64) name.resize(64);
            if (keyword.size() > 24) keyword.resize(24);
            const std::string idLow = tools3000::core::WinUtils::toLower(id);
            if (!seenIds.insert(idLow).second) continue;
            cleanEngines.push_back({
                {"id", id},
                {"name", name},
                {"keyword", tools3000::core::WinUtils::toLower(keyword)},
                {"urlTemplate", urlTemplate},
                {"enabled", eng.value("enabled", true)},
                {"builtin", eng.value("builtin", false)},
            });
        }
    }
    if (cleanEngines.empty()) {
        cleanEngines = base["engines"];
    }

    bool defaultExists = false;
    std::string firstEnabledId;
    for (const auto& eng : cleanEngines) {
        const std::string eid = eng.value("id", std::string{});
        const bool isEn = eng.value("enabled", true);
        if (isEn && firstEnabledId.empty()) firstEnabledId = eid;
        if (eid == defaultId && isEn) defaultExists = true;
    }
    if (!defaultExists) {
        defaultId = !firstEnabledId.empty()
            ? firstEnabledId
            : cleanEngines[0].value("id", std::string("bing"));
    }

    return {
        {"enabled", enabled},
        {"defaultEngineId", defaultId},
        {"showInResults", showInResults},
        {"engines", std::move(cleanEngines)},
    };
}

static nlohmann::json readWebSearchConfigFromConfig() {
    auto& cfg = tools3000::core::ConfigManager::instance();
    const auto raw = cfg.get<nlohmann::json>("/search/webSearch", nlohmann::json{});
    return sanitizeWebSearchConfigJson(raw);
}

/// 既供 `search.query` 正式融合，也供 `search.queryLocalInstant` 实现 0ms 本地瞬出（严守 DEMAND_START）。
/// 支持可选请求级开关/排序快照 `reqOverrides`，彻底消除「保存设置异步落盘 vs 立即重搜」的并发竞态。
static nlohmann::json buildLocalFusedResultsShared(
    const std::string& query,
    const nlohmann::json& baseFilesJson,
    bool launcherFirstFallback,
    uint64_t requestedLimit,
    bool pinnedOnly = false,
    const nlohmann::json* reqOverrides = nullptr) {
    auto& cfg = tools3000::core::ConfigManager::instance();
    const bool hasReqObj = (reqOverrides != nullptr && reqOverrides->is_object());
    const bool includeBookmarks = (hasReqObj && reqOverrides->contains("includeBookmarks") && (*reqOverrides)["includeBookmarks"].is_boolean())
        ? (*reqOverrides)["includeBookmarks"].get<bool>()
        : cfg.get<bool>("/search/includeBookmarks", true);
    const bool enableAppsAndCommands = (hasReqObj && reqOverrides->contains("enableAppsAndCommands") && (*reqOverrides)["enableAppsAndCommands"].is_boolean())
        ? (*reqOverrides)["enableAppsAndCommands"].get<bool>()
        : cfg.get<bool>("/search/enableAppsAndCommands", true);
    const auto bmFilter = readBookmarkFilterFromConfig();
    const auto rankingProfile = launcherFirstFallback
        ? tools3000::search::RankingProfile::LauncherFirst
        : tools3000::search::parseRankingProfile(
              (hasReqObj && reqOverrides->contains("rankingProfile") && (*reqOverrides)["rankingProfile"].is_string())
                  ? (*reqOverrides)["rankingProfile"].get<std::string>()
                  : cfg.get<std::string>("/search/rankingProfile", "balanced_frecency"));
    const auto resultTypeOrder = (hasReqObj && reqOverrides->contains("resultTypeOrder") && (*reqOverrides)["resultTypeOrder"].is_array())
        ? tools3000::search::normalizeResultTypeOrder((*reqOverrides)["resultTypeOrder"])
        : readResultTypeOrderFromConfig();
    const auto disabledList = (hasReqObj && reqOverrides->contains("disabledResultTypes") && (*reqOverrides)["disabledResultTypes"].is_array())
        ? tools3000::search::normalizeDisabledResultTypes((*reqOverrides)["disabledResultTypes"])
        : readDisabledResultTypesFromConfig();
    std::unordered_set<std::string> disabledSet(disabledList.begin(), disabledList.end());
    const bool allowBookmarksType = includeBookmarks && (disabledSet.find("bookmark") == disabledSet.end());
    const bool allowAppsType = enableAppsAndCommands && (disabledSet.find("app") == disabledSet.end());
    const bool allowCommandsType = enableAppsAndCommands && (disabledSet.find("command") == disabledSet.end());
    const bool allowShortcutsType = (disabledSet.find("shortcut") == disabledSet.end());

    const auto scParsed = tools3000::search::InstalledAppIndex::parseShortcutQuery(query);
    if (scParsed.isExplicitShortcutQuery) {
        nlohmann::json localShortcuts = tools3000::search::InstalledAppIndex::instance().searchLocalShortcuts(
            scParsed.cleanQuery,
            static_cast<size_t>((std::min<uint64_t>)(requestedLimit == 0 ? 100u : requestedLimit, 200u)),
            /*allowEmptyQuery=*/true);
        nlohmann::json filesCopy = baseFilesJson.is_array() ? baseFilesJson : nlohmann::json::array();
        if (localShortcuts.empty() && filesCopy.empty()) {
            return nlohmann::json::array();
        }
        auto& frecencyStore = tools3000::search::LauncherFrecencyStore::instance();
        frecencyStore.applyToResults(filesCopy);
        frecencyStore.applyToResults(localShortcuts);
        tools3000::search::FusionOptions scOpts;
        scOpts.profile = tools3000::search::RankingProfile::LauncherFirst;
        scOpts.resultTypeOrder = tools3000::search::defaultResultTypeOrderForProfile(
            tools3000::search::RankingProfile::LauncherFirst);
        scOpts.maxTotalResults = static_cast<size_t>((std::max<uint64_t>)(
            requestedLimit == 0 ? 100u : requestedLimit,
            static_cast<uint64_t>(filesCopy.size()) + static_cast<uint64_t>(localShortcuts.size())));
        auto fusedSc = tools3000::search::fuseSearchResults(
            filesCopy, nlohmann::json::array(), nlohmann::json::array(), nlohmann::json::array(),
            scOpts, localShortcuts);
        if (!pinnedOnly) {
            return fusedSc;
        }
        nlohmann::json pinnedSc = nlohmann::json::array();
        if (fusedSc.is_array()) {
            for (auto& item : fusedSc) {
                if (item.is_object() && item.value("topHitPinned", false)) {
                    pinnedSc.push_back(std::move(item));
                }
            }
        }
        return pinnedSc;
    }

    nlohmann::json mixedBookmarks = nlohmann::json::array();
    if (allowBookmarksType &&
        tools3000::search::BrowserBookmarkIndex::shouldMixBookmarksInGeneralQuery(query)) {
        mixedBookmarks = tools3000::search::BrowserBookmarkIndex::instance().searchLocalBookmarks(
            query, 6u, 55, &bmFilter);
    }

    nlohmann::json mixedCommands = nlohmann::json::array();
    nlohmann::json mixedApps = nlohmann::json::array();
    nlohmann::json mixedShortcuts = nlohmann::json::array();
    if ((allowAppsType || allowCommandsType || allowShortcutsType) &&
        tools3000::search::SystemCommandCatalog::shouldMixLauncherInGeneralQuery(query)) {
        if (allowCommandsType)
            mixedCommands = tools3000::search::SystemCommandCatalog::searchCommandsToJson(query, 10u, false, isPreferChineseLanguageFromConfig());
        if (allowAppsType)
            mixedApps = tools3000::search::InstalledAppIndex::instance().searchLocalApps(query, 12u, false);
        if (allowShortcutsType)
            mixedShortcuts = tools3000::search::InstalledAppIndex::instance().searchLocalShortcuts(query, 12u, false);

        const auto workspaces = allowCommandsType
            ? tools3000::core::WindowKitController::instance().listSearchableWorkspacesJson()
            : nlohmann::json::array();
        if (workspaces.is_array() && !workspaces.empty()) {
            const std::string qLower = tools3000::core::WinUtils::toLower(query);
            const bool explicitWs = (qLower.rfind("ws:", 0) == 0 || qLower.rfind("workspace:", 0) == 0);
            std::string needle = explicitWs ? qLower.substr(qLower.rfind("ws:", 0) == 0 ? 3 : 10) : qLower;
            while (!needle.empty() && needle.front() == ' ') needle.erase(needle.begin());
            for (const auto& ws : workspaces) {
                if (!ws.is_object()) continue;
                const std::string wsId = ws.value("id", std::string{}), wsName = ws.value("name", std::string{});
                if (wsId.empty() || wsName.empty()) continue;
                const std::string nameLower = tools3000::core::WinUtils::toLower(wsName);
                const std::string idLower = tools3000::core::WinUtils::toLower(wsId);
                if ((explicitWs && needle.empty()) || (!needle.empty() && (nameLower.find(needle) != std::string::npos || idLower.find(needle) != std::string::npos))) {
                    mixedCommands.push_back({{"name", wsName}, {"path", "ws://" + wsId}, {"directory", "Tools3000 Workspaces"}, {"extension", ""}, {"isDirectory", false}, {"size", 0}, {"resultType", "command"}, {"iconHint", "layout"}, {"launcherScore", explicitWs ? 1600 : 1120}, {"score", explicitWs ? 1600 : 1120}});
                }
            }
        }
    }

    nlohmann::json exactPinnedMatches = nlohmann::json::array();
    {
        const bool hasFolderScope = hasReqObj && reqOverrides->contains("folderScope") &&
            (*reqOverrides)["folderScope"].is_string() &&
            !(*reqOverrides)["folderScope"].get_ref<const std::string&>().empty();
        const std::string reqMode = (hasReqObj && reqOverrides->contains("searchMode") && (*reqOverrides)["searchMode"].is_string())
            ? (*reqOverrides)["searchMode"].get<std::string>()
            : std::string{};
        const bool isContentOnly = (reqMode == "content") || tools3000::search::hasExplicitContentQuerySyntax(query);
        if (!hasFolderScope && !isContentOnly) {
            const nlohmann::json pinnedItemsRaw = cfg.get<nlohmann::json>("/search/pinnedItems", nlohmann::json::array());
            exactPinnedMatches = tools3000::search::matchPinnedItemsForExactKeyword(pinnedItemsRaw, query);
        }
    }

    if (exactPinnedMatches.empty() &&
        mixedBookmarks.empty() && mixedCommands.empty() && mixedApps.empty() && mixedShortcuts.empty()) {
        return pinnedOnly ? nlohmann::json::array() : baseFilesJson;
    }

    nlohmann::json filesCopy = baseFilesJson.is_array() ? baseFilesJson : nlohmann::json::array();
    auto& frecencyStore = tools3000::search::LauncherFrecencyStore::instance();
    frecencyStore.applyToResults(filesCopy);
    frecencyStore.applyToResults(mixedApps);
    frecencyStore.applyToResults(mixedCommands);
    frecencyStore.applyToResults(mixedBookmarks);
    frecencyStore.applyToResults(mixedShortcuts);

    tools3000::search::FusionOptions fusionOpts;
    fusionOpts.profile = rankingProfile;
    fusionOpts.resultTypeOrder = resultTypeOrder;
    fusionOpts.disabledTypes = std::move(disabledSet);
    fusionOpts.maxTotalResults = static_cast<size_t>((std::max<uint64_t>)(
        requestedLimit == 0 ? 100u : requestedLimit,
        static_cast<uint64_t>(filesCopy.size()) + 16u));

    auto fused = tools3000::search::fuseSearchResults(
        filesCopy,
        mixedApps,
        mixedCommands,
        mixedBookmarks,
        fusionOpts,
        mixedShortcuts);
    if (!exactPinnedMatches.empty()) {
        fused = tools3000::search::prependPinnedKeywordMatches(exactPinnedMatches, fused);
    }

    if (!pinnedOnly) {
        return fused;
    }

    // 瞬搜仅返回与最终正式列表顶部 100% 像素对齐的 topHitPinned 项，避免后续文件补齐时顶部跳动
    nlohmann::json pinned = nlohmann::json::array();
    if (fused.is_array()) {
        for (auto& item : fused) {
            if (item.is_object() && item.value("topHitPinned", false)) {
                pinned.push_back(std::move(item));
            }
        }
    }
    return pinned;
}

struct ScmInstallState {
    bool installed = false;
    bool running = false;
    bool binaryPathMatches = false;
};

/// 只读探测 Tools3000_SearchService SCM 注册状态（严格绝不调用 StartServiceW，100% 遵守 DEMAND_START）
ScmInstallState queryScmInstallStateReadOnly() {
    ScmInstallState st{};
    SC_HANDLE scm = OpenSCManagerW(nullptr, nullptr, SC_MANAGER_CONNECT);
    if (!scm) return st;
    SC_HANDLE svc = OpenServiceW(scm, L"Tools3000_SearchService", SERVICE_QUERY_STATUS | SERVICE_QUERY_CONFIG);
    if (svc) {
        st.installed = true;
        SERVICE_STATUS_PROCESS ssp{};
        DWORD bytesNeeded = 0;
        if (QueryServiceStatusEx(svc, SC_STATUS_PROCESS_INFO, reinterpret_cast<LPBYTE>(&ssp),
                                 sizeof(ssp), &bytesNeeded)) {
            st.running = (ssp.dwCurrentState == SERVICE_RUNNING);
        }
        DWORD cfgBytes = 0;
        QueryServiceConfigW(svc, nullptr, 0, &cfgBytes);
        if (cfgBytes > 0) {
            std::vector<BYTE> buf(cfgBytes);
            auto* cfg = reinterpret_cast<QUERY_SERVICE_CONFIGW*>(buf.data());
            if (QueryServiceConfigW(svc, cfg, cfgBytes, &cfgBytes) && cfg->lpBinaryPathName) {
                std::wstring registered = cfg->lpBinaryPathName;
                if (!registered.empty() && registered.front() == L'"') {
                    const size_t q = registered.find(L'"', 1);
                    if (q != std::wstring::npos) registered = registered.substr(1, q - 1);
                }
                const auto expected = (tools3000::core::WinUtils::getExeDirectory() / L"Tools3000_Service.exe").lexically_normal();
                const auto actual = std::filesystem::path(registered).lexically_normal();
                st.binaryPathMatches = (_wcsicmp(expected.c_str(), actual.c_str()) == 0);
            }
        }
        CloseServiceHandle(svc);
    }
    CloseServiceHandle(scm);
    return st;
}

/// 便携版一键安装/修复系统级 LocalSystem MFT 搜索服务（仅需一次 UAC，授权标准用户零 UAC 按需启动）
nlohmann::json installSystemSearchServiceOnce() {
    const std::filesystem::path serviceExe =
        (tools3000::core::WinUtils::getExeDirectory() / L"Tools3000_Service.exe").lexically_normal();
    std::error_code ec;
    if (!std::filesystem::exists(serviceExe, ec)) {
        return {{"success", false}, {"error", "Tools3000_Service.exe not found"}};
    }

    // 与 installer.iss:770 保持单一事实源 SDDL：仅授予标准用户 SERVICE_START/QUERY 权，不开放服务修改权
    const std::wstring exePathEscaped = serviceExe.wstring();
    const std::wstring psScript =
        L"$ErrorActionPreference='Stop'; "
        L"$svc='Tools3000_SearchService'; "
        L"$bin='\"' + '" + exePathEscaped + L"' + '\"'; "
        L"$sddl='D:(A;;CCLCSWRPWPDTLOCRRC;;;SY)(A;;CCDCLCSWRPWPDTLOCRSDRCWDWO;;;BA)(A;;CCLCSWRPLOCRRC;;;IU)(A;;CCLCSWRPLOCRRC;;;AU)(A;;CCLCSWRPLOCRRC;;;SU)'; "
        L"$exists = (Get-Service -Name $svc -ErrorAction SilentlyContinue) -ne $null; "
        L"if ($exists) { "
        L"  & sc.exe stop $svc | Out-Null; Start-Sleep -Milliseconds 300; "
        L"  & sc.exe config $svc binPath= $bin start= demand obj= LocalSystem DisplayName= 'Tools3000 Search Indexing Service' | Out-Null "
        L"} else { "
        L"  & sc.exe create $svc binPath= $bin start= demand obj= LocalSystem DisplayName= 'Tools3000 Search Indexing Service' | Out-Null "
        L"}; "
        L"if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; "
        L"& sc.exe sdset $svc $sddl | Out-Null; "
        L"exit $LASTEXITCODE";

    const std::wstring params = L"-NoProfile -NonInteractive -WindowStyle Hidden -Command \"" + psScript + L"\"";
    SHELLEXECUTEINFOW sei{};
    sei.cbSize = sizeof(sei);
    sei.fMask = SEE_MASK_NOCLOSEPROCESS;
    sei.lpVerb = tools3000::core::WinUtils::isCurrentProcessElevated() ? L"open" : L"runas";
    sei.lpFile = L"powershell.exe";
    sei.lpParameters = params.c_str();
    sei.nShow = SW_HIDE;

    if (!ShellExecuteExW(&sei)) {
        const DWORD err = GetLastError();
        return {
            {"success", false},
            {"cancelled", err == ERROR_CANCELLED},
            {"errorCode", err},
            {"error", err == ERROR_CANCELLED ? "UAC elevation cancelled" : "failed to launch elevated installer"}
        };
    }
    DWORD exitCode = 1;
    if (sei.hProcess) {
        WaitForSingleObject(sei.hProcess, 30000);
        GetExitCodeProcess(sei.hProcess, &exitCode);
        CloseHandle(sei.hProcess);
    }
    if (exitCode != 0) {
        return {{"success", false}, {"errorCode", exitCode}, {"error", "sc.exe service registration failed"}};
    }

    // 若之前正在跑无权便携回退进程，优雅停掉它以便下次搜索直接无缝唤醒新的 LocalSystem 真 MFT 服务
    if (!g_searchPipe.empty() && isAnySearchPipeReady(1)) {
        DWORD stopErr = ERROR_SUCCESS;
        (void)querySearchService(R"({"action":"shutdown","saveSnapshot":true})", stopErr, /*autoStart=*/false, 3000);
        closeAllPooledPipes();
        g_serviceConfirmedReady.store(false, std::memory_order_release);
        g_serviceSpawnedByUs.store(false, std::memory_order_release);
        g_memoryPolicySynced.store(false, std::memory_order_release);
    }

    const auto verifyState = queryScmInstallStateReadOnly();
    return {
        {"success", verifyState.installed},
        {"scmServiceInstalled", verifyState.installed},
        {"scmBinaryMatches", verifyState.binaryPathMatches}
    };
}

/// 将外部 Everything IPC 查询翻译为 Tools3000 搜索管道请求（仅外部发来查询时才按需唤醒服务）
tools3000::search::EverythingIpcQueryReply handleExternalEverythingQuery(
    const tools3000::search::EverythingIpcQuery& query) {
    tools3000::search::EverythingIpcQueryReply reply{};
    if (g_searchPluginShuttingDown.load(std::memory_order_acquire)) return reply;

    using namespace tools3000::search::EverythingIpcConstants;
    const std::string rawUtf8 = tools3000::core::WinUtils::wstringToUtf8(query.searchString);
    std::string translatedQuery;
    bool matchPath = false;
    bool caseSensitive = false;
    tools3000::search::EverythingIpcBridge::translateExternalQuery(
        query, translatedQuery, matchPath, caseSensitive);
    if (translatedQuery.empty()) {
        translatedQuery = "*";
    }

    const uint32_t maxWant = (query.maxResults == 0 || query.maxResults == 0xFFFFFFFFu)
        ? 500u
        : (std::min)(query.maxResults, 2000u);
    const uint32_t fetchLimit = static_cast<uint32_t>(
        (std::min<uint64_t>)(static_cast<uint64_t>(query.offset) + maxWant, 2500ull));

    nlohmann::json req = {
        {"query", translatedQuery},
        {"limit", fetchLimit},
        {"caseSensitive", caseSensitive},
        {"matchPath", matchPath},
        {"pinyinEnabled", false}
    };
    const std::string reqPayload = req.dump();

    constexpr ULONGLONG kColdIndexWaitBudgetMs = 3500ull;
    constexpr DWORD kColdIndexPollIntervalMs = 150u;
    ULONGLONG retryDeadline = 0;
    uint32_t attempts = 0;
    DWORD lastPipeErr = ERROR_SUCCESS;
    nlohmann::json finalParsed;
    bool hasParsed = false;

    while (!g_searchPluginShuttingDown.load(std::memory_order_acquire)) {
        ++attempts;
        DWORD pipeErr = ERROR_SUCCESS;
        auto resp = querySearchService(
            reqPayload, pipeErr, /*autoStart=*/true, /*timeoutMs=*/8000, /*allowExternalDemandStart=*/true);
        lastPipeErr = pipeErr;

        if (!resp || resp->empty()) {
            const bool transientColdPipe = (pipeErr == ERROR_TIMEOUT || pipeErr == ERROR_PIPE_BUSY);
            if (!transientColdPipe) break;
            const ULONGLONG now = GetTickCount64();
            if (retryDeadline == 0) retryDeadline = now + kColdIndexWaitBudgetMs;
            if (now >= retryDeadline) break;
            Sleep(static_cast<DWORD>((std::min<ULONGLONG>)(kColdIndexPollIntervalMs, retryDeadline - now)));
            continue;
        }

        if (!g_memoryPolicySynced.load(std::memory_order_acquire)) {
            (void)pushMemoryPolicyToRunningService(false);
        }

        try {
            finalParsed = nlohmann::json::parse(*resp);
            hasParsed = true;
        } catch (...) {
            LOG_WARN("EverythingIpc: failed to parse search service JSON response (bytes={})", resp->size());
            break;
        }

        const auto resIt = finalParsed.find("results");
        const bool hasResults = (resIt != finalParsed.end() && resIt->is_array() && !resIt->empty());
        if (hasResults) break;

        // 冷启动首次唤醒：若服务正处于初始化/加载/增量建索引中，在 3500ms 预算内轮询直至就绪
        const bool stillIndexing =
            finalParsed.value("initializing", false) ||
            finalParsed.value("indexing", false) ||
            finalParsed.value("loading", false) ||
            finalParsed.value("partialIndex", false) ||
            (finalParsed.contains("ready") && !finalParsed.value("ready", true)) ||
            (finalParsed.contains("available") && !finalParsed.value("available", true) &&
             finalParsed.value("error", std::string{}) == "search service initializing") ||
            (finalParsed.contains("totalIndexedFiles") && finalParsed.value("totalIndexedFiles", uint64_t{0}) == 0u);
        if (!stillIndexing) break;

        const ULONGLONG now = GetTickCount64();
        if (retryDeadline == 0) retryDeadline = now + kColdIndexWaitBudgetMs;
        if (now >= retryDeadline) break;
        Sleep(static_cast<DWORD>((std::min<ULONGLONG>)(kColdIndexPollIntervalMs, retryDeadline - now)));
    }

    if (hasParsed) {
        const auto it = finalParsed.find("results");
        if (it != finalParsed.end() && it->is_array()) {
            reply.items.reserve(it->size());
            for (const auto& entry : *it) {
                if (!entry.is_object()) continue;
                tools3000::search::EverythingIpcResultItem item{};
                const std::string pathUtf8 = entry.value("path", std::string{});
                const std::string nameUtf8 = entry.value("name", std::string{});
                item.fullPath = tools3000::core::WinUtils::utf8ToWstring(pathUtf8);
                item.fileName = tools3000::core::WinUtils::utf8ToWstring(nameUtf8);
                tools3000::search::EverythingIpcBridge::splitFullPath(item.fullPath, item.path, item.fileName);
                item.isDirectory = entry.value("isDirectory", false);
                item.fileSize = entry.value("size", uint64_t{0});
                item.dateCreated = entry.value("creationTime", uint64_t{0});
                item.dateModified = entry.value("lastWriteTime", uint64_t{0});
                item.dateAccessed = entry.value("lastAccessTime", uint64_t{0});
                item.fileAttributes = entry.value("attributes", uint32_t{0});
                if (item.isDirectory) ++reply.totalFolders;
                else ++reply.totalFiles;
                reply.items.push_back(std::move(item));
            }
            reply.totalItems = static_cast<uint32_t>(reply.items.size());
        }
    } else if (lastPipeErr != ERROR_SUCCESS) {
        LOG_WARN("EverythingIpc: search pipe unavailable ver={} flags=0x{:X} raw='{}' translated='{}' err={} attempts={}",
                 query.isVersion2 ? 2 : 1, query.searchFlags, rawUtf8, translatedQuery, lastPipeErr, attempts);
    }

    LOG_DEBUG("EverythingIpc: query ver={} flags=0x{:X} reqFlags=0x{:X} raw='{}' translated='{}' matchPath={} case={} items={} attempts={}",
              query.isVersion2 ? 2 : 1, query.searchFlags, query.requestFlags,
              rawUtf8, translatedQuery, matchPath, caseSensitive, reply.items.size(), attempts);
    return reply;
}

void syncEverythingIpcBridgeFromConfig() {
    auto& cfg = tools3000::core::ConfigManager::instance();
    const bool enabled = cfg.get<bool>("/search/everythingIpcCompat", false);
    if (enabled) {
        std::wstring testClassOverride;
        wchar_t e2eFlag[8]{};
        if (GetEnvironmentVariableW(L"TOOLS3000_E2E", e2eFlag, 8) > 0 && e2eFlag[0] == L'1') {
            wchar_t clsBuf[128]{};
            const DWORD n = GetEnvironmentVariableW(L"TOOLS3000_EVERYTHING_IPC_CLASS_OVERRIDE", clsBuf, 128);
            if (n > 0 && n < 128) {
                testClassOverride.assign(clsBuf, n);
            }
        }
        tools3000::search::EverythingIpcBridge::instance().start(
            handleExternalEverythingQuery,
            []() {
                const auto scm = queryScmInstallStateReadOnly();
                return scm.installed || tools3000::core::WinUtils::isCurrentProcessElevated();
            },
            testClassOverride.empty() ? nullptr : testClassOverride.c_str());
    } else {
        tools3000::search::EverythingIpcBridge::instance().stop();
    }
}

}  // namespace

namespace tools3000::search {

class SearchPlugin : public tools3000::core::IPlugin {
public:
    const char* getName() const override { return "Search"; }
    const char* getVersion() const override { return tools3000::version::string(); }

    bool initialize() override {
        LOG_INFO("SearchPlugin: 初始化搜索引擎");
        g_searchPluginShuttingDown.store(false, std::memory_order_release);
        g_memoryPolicySynced.store(false, std::memory_order_release);
        if (!initializePipeEndpoint()) return false;
        g_searchWindowExplicitlyShown.store(false);
        tools3000::search::InstalledAppIndex::instance().setPortableAppDirs(
            tools3000::search::readPortableAppDirsFromConfig());
        tools3000::search::InstalledAppIndex::instance().setCustomShortcutDirs(
            tools3000::search::readCustomShortcutDirsFromConfig());
        {
            auto& cfg = tools3000::core::ConfigManager::instance();
            const std::string rawPreview = cfg.get<std::string>(
                "/search/previewShortcut", tools3000::core::kDefaultSearchPreviewShortcut);
            const std::string toggleSearchHk = cfg.get<std::string>(
                "/hotkeys/Toggle Search", "Alt+Space");
            const bool previewCustomized = cfg.get<bool>("/search/previewShortcutCustomized", false);
            const std::string effectivePreview = tools3000::core::resolveEffectiveSearchPreviewShortcut(
                rawPreview, toggleSearchHk, previewCustomized);
            if (effectivePreview != rawPreview) {
                cfg.set<std::string>("/search/previewShortcut", effectivePreview);
            }
            syncSearchPreviewShortcutToHook(effectivePreview);
        }
        syncEverythingIpcBridgeFromConfig();
        // 仅加载配置进入休眠态，严守 DEMAND_START：0 线程、0 网络探测、0 服务唤醒
        tools3000::search::UserFolderIndexWorker::instance().setConfigs(
            tools3000::search::readIndexedFoldersFromConfig(), /*deleteSnapshotsForRemoved=*/false);

        auto& mb = tools3000::core::MessageBridge::instance();
        
        mb.registerHandler("search.query", [](const nlohmann::json& params) -> nlohmann::json {
            if (!params.is_object()) return invalidSearchRequest("search params must be an object");
            const auto queryIt = params.find("query");
            if (queryIt == params.end() || !queryIt->is_string()) {
                return invalidSearchRequest("query must be a string");
            }
            std::string query = queryIt->get<std::string>();
            if (query.empty()) {
                return {{"results", nlohmann::json::array()}, {"available", true}};
            }

            if (query.size() > tools3000::service::search_limits::MaxQueryUtf8Bytes) {
                return invalidSearchRequest("query exceeds 1024-byte limit");
            }
            tools3000::core::StatsManager::instance().recordFeatureUsage("use_sch");

            const auto makeOfflineResponse = [&](nlohmann::json results, auto t0) -> nlohmann::json {
                const auto elapsed = std::chrono::duration_cast<std::chrono::milliseconds>(
                    std::chrono::steady_clock::now() - t0).count();
                nlohmann::json resp = {
                    {"results", std::move(results)},
                    {"available", true},
                    {"status", "ready"},
                    {"hasMore", false},
                    {"elapsedMs", elapsed}
                };
                if (params.contains("queryId")) {
                    resp["queryId"] = params["queryId"];
                }
                return resp;
            };

            const uint64_t offlineLimit = params.contains("limit") && params["limit"].is_number_unsigned()
                ? (std::min<uint64_t>)(params["limit"].get<uint64_t>(), 200u)
                : 80u;
            const size_t safeOfflineLimit = static_cast<size_t>(offlineLimit == 0 ? 80u : offlineLimit);
            {
                const auto t0 = std::chrono::steady_clock::now();
                if (auto offlineHits = tryRunExplicitOfflineQuery(query, params, safeOfflineLimit, true)) {
                    return makeOfflineResponse(std::move(*offlineHits), t0);
                }
            }

            // Expand desktop user environment variables (`%APPDATA%`, `%LOCALAPPDATA%`,
            // `%USERPROFILE%`, `%TEMP%`, etc.) on the interactive client before IPC (`MED-13`).
            query = expandClientUserEnvUtf8(query, tools3000::service::search_limits::MaxQueryUtf8Bytes);

            if (!validStringArray(params, "drives", tools3000::service::search_limits::MaxDriveItems, 2) ||
                !validStringArray(params, "excludes", tools3000::service::search_limits::MaxExcludeItems,
                                  tools3000::service::search_limits::MaxExcludeUtf8Bytes) ||
                !validStringArray(params, "contentCustomExts", tools3000::service::search_limits::MaxFormatItems,
                                  tools3000::service::search_limits::MaxFormatUtf8Bytes) ||
                !validStringArray(params, "contentDisabledExts", tools3000::service::search_limits::MaxFormatItems,
                                  tools3000::service::search_limits::MaxFormatUtf8Bytes)) {
                return invalidSearchRequest("search options exceed their limits");
            }

            nlohmann::json normalized = params;
            if (auto mergedExcludes = buildEffectiveSearchExcludes(normalized, query); !mergedExcludes.empty()) {
                normalized["excludes"] = std::move(mergedExcludes);
            }
            applySearchQueryConfigDefaults(normalized);

            // 合并前端局部自定义/禁用后缀与 ConfigManager 中的内容格式偏好
            {
                if (!normalized.contains("contentCustomExts")) {
                    const auto cfgCustomExts = getCustomContentExtsFromConfig();
                    if (!cfgCustomExts.empty()) {
                        normalized["contentCustomExts"] = cfgCustomExts;
                    }
                }
                const auto mergedDisabledExts = mergeDisabledContentExtensions(
                    normalized,
                    getDisabledContentExtsFromConfig(),
                    tools3000::service::search_limits::MaxFormatItems);
                if (!mergedDisabledExts.empty() || normalized.contains("contentDisabledExts")) {
                    normalized["contentDisabledExts"] = mergedDisabledExts;
                }
            }

            // 智能跨模块联动：将文件对话框增强 (DialogEnhancer) 记录的常用/收藏工作区路径下发给搜索引擎作为 Top 优先扫描源
            const auto dialogPriorities = getDialogPriorityPathsFromConfig();
            if (!dialogPriorities.empty()) {
                nlohmann::json diagArr = nlohmann::json::array();
                for (const auto& [dpath, score] : dialogPriorities) {
                    diagArr.push_back({{"path", dpath}, {"score", score}});
                }
                normalized["dialogPriorities"] = std::move(diagArr);
            }

            const std::string modeValue = normalized.value("searchMode", "name");
            const bool isContentSearch = modeValue == "content" ||
                                         modeValue == "both" ||
                                         hasExplicitContentQuerySyntax(query);
            const std::uint64_t autoDefaultLimit = isContentSearch
                ? tools3000::service::search_limits::DefaultContentMaxResults
                : tools3000::service::search_limits::MaxResults;

            if (const auto limitIt = normalized.find("limit"); limitIt != normalized.end()) {
                if (!limitIt->is_number_integer() && !limitIt->is_number_unsigned()) {
                    return invalidSearchRequest("limit must be an integer");
                }
                std::uint64_t limit = autoDefaultLimit;
                if (limitIt->is_number_unsigned()) {
                    limit = limitIt->get<std::uint64_t>();
                    if (limit == 0) limit = autoDefaultLimit;
                } else {
                    const auto signedLimit = limitIt->get<std::int64_t>();
                    limit = signedLimit <= 0 ? autoDefaultLimit
                                             : static_cast<std::uint64_t>(signedLimit);
                }
                normalized["limit"] = (std::min<std::uint64_t>)(
                    limit, tools3000::service::search_limits::MaxResults);
            }
            if (normalized.contains("progressive") && !normalized["progressive"].is_boolean()) {
                return invalidSearchRequest("progressive must be a boolean");
            }
            if (normalized.contains("cursor") && !normalized["cursor"].is_null() &&
                !normalized["cursor"].is_number_integer() && !normalized["cursor"].is_number_unsigned()) {
                return invalidSearchRequest("cursor must be an integer");
            }
            if (normalized.contains("planId") && !normalized["planId"].is_null() &&
                !normalized["planId"].is_number_integer() && !normalized["planId"].is_number_unsigned()) {
                return invalidSearchRequest("planId must be an integer");
            }
            normalized["query"] = query;
            const std::string payload = normalized.dump();

            const DWORD queryTimeout = isContentSearch ? 1800000 : 25000;
            const uint64_t reqCursor = normalized.contains("cursor") && normalized["cursor"].is_number_unsigned()
                ? normalized["cursor"].get<uint64_t>()
                : 0u;
            if (isContentSearch && !query.empty() && reqCursor == 0) {
                tools3000::core::StatsManager::instance().recordFeatureUsage("use_sch_ft");
            }

            // 辅助函数：将本地离线应用 / 系统命令 / 浏览器书签与可选服务端文件结果按 3 档策略融合。
            // 既用于服务就绪时的首页融合，也用于在服务刚唤醒 (initializing/starting) 时 0ms 秒出本地应用，
            // 彻底消除“搜应用先闪无结果、几秒后才出现”的体验断层。
            const auto buildLocalFusedResults = [&](const nlohmann::json& baseFilesJson, bool launcherFirstFallback) -> nlohmann::json {
                const uint64_t requestedLimit = normalized.contains("limit") && normalized["limit"].is_number_unsigned()
                    ? normalized["limit"].get<uint64_t>()
                    : 100u;
                return buildLocalFusedResultsShared(
                    query, baseFilesJson, launcherFirstFallback, requestedLimit, /*pinnedOnly=*/false, &normalized);
            };

            DWORD pipeError = ERROR_SUCCESS;
            auto response = querySearchService(payload, pipeError, true, queryTimeout);

            if (response) {
                try {
                    auto result = nlohmann::json::parse(*response);
                    const bool isInit = result.value("initializing", false);
                    if (!isInit) {
                        g_serviceConfirmedReady.store(true, std::memory_order_relaxed);
                        if (!g_memoryPolicySynced.load(std::memory_order_acquire)) {
                            (void)pushMemoryPolicyToRunningService(false);
                        }
                        if (!tools3000::search::UserFolderIndexWorker::instance().isActive()) {
                            tools3000::search::activateUserFolderWorkerIfServiceOnline(makeFolderIndexBridgeCallbacks());
                        }
                    }
                    result["available"] = !isInit;
                    result["status"] = isInit ? "starting" : "ready";

                    // 非纯全文模式（含 name 与 both）首片查询均严格遵循 rankingProfile 融合本地系统设置/应用/书签；
                    // 仅显式纯全文（mode=="content" 或含 content: 语法）才保持纯粹文档正文结果。
                    const bool allowLocalLauncherFusion =
                        modeValue != "content" && !hasExplicitContentQuerySyntax(query);
                    if (allowLocalLauncherFusion &&
                        reqCursor == 0 &&
                        !result.value("cancelled", false)) {
                        if (!isInit && result.contains("results") && result["results"].is_array()) {
                            result["results"] = buildLocalFusedResults(result["results"], false);
                        } else if (isInit) {
                            auto localOnly = buildLocalFusedResults(nlohmann::json::array(), true);
                            if (localOnly.is_array() && !localOnly.empty()) {
                                result["results"] = std::move(localOnly);
                                result["partialLocalResults"] = true;
                            }
                        }
                    }

                    const auto resultIt = result.find("results");
                    const size_t resultCount = resultIt != result.end() && resultIt->is_array()
                        ? resultIt->size() : 0;
                    LOG_DEBUG("SearchPlugin query completed: mode={}, queryId={}, results={}, cancelled={}, elapsedMs={}",
                              modeValue, normalized.value("queryId", std::uint64_t{0}),
                              resultCount, result.value("cancelled", false), result.value("elapsedMs", 0));
                    return result;
                } catch (...) {
                    LOG_ERROR("SearchPlugin: 无法解析 JSON 结果");
                }
            } else {
                LOG_WARN("SearchPlugin: 管道调用超时或返回空, error={}", pipeError);
            }

            if (isPipeTransientBusyError(pipeError)) {
                return {
                    {"results", nlohmann::json::array()},
                    {"available", true},
                    {"status", "busy"},
                    {"busy", true},
                    {"error", "search service busy"}
                };
            }

            const bool isConfirmedReady = g_serviceConfirmedReady.load(std::memory_order_relaxed);
            if (pipeError == ERROR_TIMEOUT && isConfirmedReady) {
                return {
                    {"results", nlohmann::json::array()},
                    {"available", true},
                    {"status", "timeout"},
                    {"error", "search query timed out"}
                };
            }

            const bool isStarting = pipeError == ERROR_FILE_NOT_FOUND ||
                                    g_warmupInFlight.load(std::memory_order_acquire) ||
                                    (!isConfirmedReady &&
                                     (pipeError == ERROR_TIMEOUT || g_serviceSpawnedByUs.load()));
            const char* statusError = pipeError == ERROR_NOT_SUPPORTED
                ? "search service is attached to another Windows user or session"
                : (isStarting ? "search service starting" : "search service unavailable");
            nlohmann::json fallbackResults = nlohmann::json::array();
            bool hasPartialLocal = false;
            if (isStarting && !isContentSearch && reqCursor == 0) {
                auto localOnly = buildLocalFusedResults(nlohmann::json::array(), true);
                if (localOnly.is_array() && !localOnly.empty()) {
                    fallbackResults = std::move(localOnly);
                    hasPartialLocal = true;
                }
            }
            nlohmann::json fallbackResp = {
                {"results", std::move(fallbackResults)},
                {"available", false},
                {"status", isStarting ? "starting" : "unavailable"},
                {"error", statusError}
            };
            if (hasPartialLocal) {
                fallbackResp["partialLocalResults"] = true;
            }
            return fallbackResp;
        });

        // ── 全规模自适应虚拟视口分页协议（支持任意文件规模，恒定 O(1) 传输与内存）──
        mb.registerHandler("search.openViewport", [](const nlohmann::json& params) -> nlohmann::json {
            if (!params.is_object()) return invalidSearchRequest("search params must be an object");
            std::string query;
            if (const auto queryIt = params.find("query"); queryIt != params.end()) {
                if (!queryIt->is_string()) {
                    return invalidSearchRequest("query must be a string");
                }
                query = queryIt->get<std::string>();
            }
            if (query.size() > tools3000::service::search_limits::MaxQueryUtf8Bytes) {
                return invalidSearchRequest("query exceeds 1024-byte limit");
            }
            tools3000::core::StatsManager::instance().recordFeatureUsage("use_sch");

            const auto makeOfflineViewportResp = [&](nlohmann::json items, auto t0) -> nlohmann::json {
                const auto elapsed = std::chrono::duration_cast<std::chrono::milliseconds>(
                    std::chrono::steady_clock::now() - t0).count();
                const size_t cnt = items.is_array() ? items.size() : 0u;
                nlohmann::json resp = {
                    {"success", true},
                    {"available", true},
                    {"status", "ready"},
                    {"sessionId", 0u},
                    {"sessionMode", "local_offline"},
                    {"totalMatched", cnt},
                    {"offset", 0u},
                    {"pinnedResults", nlohmann::json::array()},
                    {"results", std::move(items)},
                    {"elapsedMs", elapsed}
                };
                if (params.contains("queryId")) {
                    resp["queryId"] = params["queryId"];
                }
                return resp;
            };

            if (!query.empty()) {
                const auto t0 = std::chrono::steady_clock::now();
                if (auto offlineHits = tryRunExplicitOfflineQuery(query, params, 200u, false)) {
                    return makeOfflineViewportResp(std::move(*offlineHits), t0);
                }
                query = expandClientUserEnvUtf8(query, tools3000::service::search_limits::MaxQueryUtf8Bytes);
            }

            if (!validStringArray(params, "drives", tools3000::service::search_limits::MaxDriveItems, 2) ||
                !validStringArray(params, "excludes", tools3000::service::search_limits::MaxExcludeItems,
                                  tools3000::service::search_limits::MaxExcludeUtf8Bytes)) {
                return invalidSearchRequest("search options exceed their limits");
            }

            nlohmann::json req = params;
            req["action"] = "openViewport";
            req["query"] = query;
            if (auto mergedExcludes = buildEffectiveSearchExcludes(req, query); !mergedExcludes.empty()) {
                req["excludes"] = std::move(mergedExcludes);
            }
            applySearchQueryConfigDefaults(req);
            {
                auto& cfg = tools3000::core::ConfigManager::instance();
                const auto vpFilterOpts = tools3000::search::resolveViewportFilterOptions(
                    req,
                    readDisabledResultTypesFromConfig(),
                    cfg.get<int>("/search/maxResults", 0));
                req["excludeFolders"] = vpFilterOpts.excludeFolders;
                req["excludeFiles"] = vpFilterOpts.excludeFiles;
                req["excludeShortcuts"] = vpFilterOpts.excludeShortcuts;
                req["maxResults"] = vpFilterOpts.maxResults;
                if (!req.contains("folderFileOrder") || !req["folderFileOrder"].is_string()) {
                    const auto typeOrder = (req.contains("resultTypeOrder") && req["resultTypeOrder"].is_array())
                        ? tools3000::search::normalizeResultTypeOrder(req["resultTypeOrder"])
                        : readResultTypeOrderFromConfig();
                    req["folderFileOrder"] = computeFolderFileOrderFromTypeOrder(typeOrder);
                }
                const bool hasFolderScope = params.contains("folderScope") &&
                    params["folderScope"].is_string() &&
                    !params["folderScope"].get_ref<const std::string&>().empty();
                if (tools3000::search::shouldBypassFileServiceForViewport(vpFilterOpts, query, hasFolderScope)) {
                    const auto t0 = std::chrono::steady_clock::now();
                    nlohmann::json localItems = query.empty()
                        ? nlohmann::json::array()
                        : buildLocalFusedResultsShared(
                              query, nlohmann::json::array(), /*launcherFirstFallback=*/true,
                              100u, /*pinnedOnly=*/false, &params);
                    return makeOfflineViewportResp(std::move(localItems), t0);
                }
            }

            const std::string sortField = req.value("sortField", std::string("relevance"));
            DWORD pipeError = ERROR_SUCCESS;
            auto response = querySearchService(req.dump(), pipeError, /*autoStart=*/true, 30000);
            if (response) {
                try {
                    auto result = nlohmann::json::parse(*response);
                    const bool isInit = result.value("initializing", false);
                    if (!isInit) {
                        g_serviceConfirmedReady.store(true, std::memory_order_relaxed);
                        if (!g_memoryPolicySynced.load(std::memory_order_acquire)) {
                            (void)pushMemoryPolicyToRunningService(false);
                        }
                        if (!tools3000::search::UserFolderIndexWorker::instance().isActive()) {
                            tools3000::search::activateUserFolderWorkerIfServiceOnline(makeFolderIndexBridgeCallbacks());
                        }
                    }
                    result["available"] = !isInit;
                    result["status"] = isInit ? "starting" : "ready";

                    // 只要存在非空常规查询（不含 ext:/folder:/doc:/video: 等纯文件限定前缀，由 shouldMix* 自动守护），
                    // 无论表格文件主体是按相关度还是按名称/修改日期/大小列排序，均严格遵循 rankingProfile
                    // 将高置信系统设置、应用与精选书签置顶至 pinnedResults（与 InstalledAppIndex.cpp L1878 契约 100% 对齐）。
                    nlohmann::json pinnedArr = nlohmann::json::array();
                    if (!query.empty() && !result.value("cancelled", false)) {
                        if (isInit) {
                            pinnedArr = buildLocalFusedResultsShared(
                                query, nlohmann::json::array(), true, 24u, /*pinnedOnly=*/false, &params);
                        } else {
                            pinnedArr = buildLocalFusedResultsShared(
                                query, nlohmann::json::array(), false, 16u, /*pinnedOnly=*/true, &params);
                        }
                    }
                    result["pinnedResults"] = std::move(pinnedArr);
                    (void)sortField;
                    return result;
                } catch (...) {
                    LOG_WARN("SearchPlugin openViewport failed to parse service JSON");
                }
            }

            if (isPipeTransientBusyError(pipeError)) {
                return {
                    {"success", false},
                    {"results", nlohmann::json::array()},
                    {"pinnedResults", nlohmann::json::array()},
                    {"available", true},
                    {"status", "busy"},
                    {"busy", true},
                    {"error", "search service busy"}
                };
            }
            const bool isConfirmedReady = g_serviceConfirmedReady.load(std::memory_order_relaxed);
            const bool isStarting = pipeError == ERROR_FILE_NOT_FOUND ||
                                    g_warmupInFlight.load(std::memory_order_acquire) ||
                                    (!isConfirmedReady &&
                                     (pipeError == ERROR_TIMEOUT || g_serviceSpawnedByUs.load()));
            nlohmann::json fallbackPinned = nlohmann::json::array();
            if (isStarting && !query.empty()) {
                fallbackPinned = buildLocalFusedResultsShared(
                    query, nlohmann::json::array(), true, 24u, /*pinnedOnly=*/false, &params);
            }
            return {
                {"success", false},
                {"results", nlohmann::json::array()},
                {"pinnedResults", std::move(fallbackPinned)},
                {"available", false},
                {"initializing", isStarting},
                {"status", isStarting ? "starting" : "unavailable"},
                {"error", isStarting ? "search service starting" : "search service unavailable"}
            };
        });

        mb.registerHandler("search.fetchViewportPage", [](const nlohmann::json& params) -> nlohmann::json {
            if (!params.is_object()) {
                return {{"success", false}, {"stale", true}, {"results", nlohmann::json::array()}};
            }
            if (g_searchPipe.empty() || !isAnySearchPipeReady(1)) {
                return {{"success", false}, {"stale", true}, {"results", nlohmann::json::array()}};
            }
            nlohmann::json req = {
                {"action", "fetchViewportPage"},
                {"sessionId", params.value("sessionId", uint64_t{0})},
                {"offset", params.value("offset", uint64_t{0})},
                {"limit", params.value("limit", uint64_t{128})}
            };
            DWORD pipeError = ERROR_SUCCESS;
            auto resp = querySearchService(req.dump(), pipeError, /*autoStart=*/false, 5000);
            if (resp && !resp->empty()) {
                try {
                    return nlohmann::json::parse(*resp);
                } catch (...) {
                }
            }
            return {{"success", false}, {"stale", true}, {"results", nlohmann::json::array()}};
        });

        auto dispatchCloseViewportFast = [](uint64_t sessionId) {
            if (g_searchPipe.empty() || !isAnySearchPipeReady(1)) {
                return;
            }
            std::thread([sessionId]() {
                DWORD err = 0;
                nlohmann::json req = {{"action", "closeViewport"}, {"sessionId", sessionId}};
                querySearchService(req.dump(), err, /*autoStart=*/false, 1500);
            }).detach();
        };

        mb.registerHandler("search.closeViewport", [dispatchCloseViewportFast](const nlohmann::json& params) -> nlohmann::json {
            const uint64_t sid = params.is_object() ? params.value("sessionId", uint64_t{0}) : 0u;
            dispatchCloseViewportFast(sid);
            return {{"success", true}};
        });

        // 0ms 纯进程内瞬搜通道（绝不触碰搜索服务管道，严守 DEMAND_START）：
        // 在全盘 300 万文件并发扫描期间（>30ms 或大词命中上万条排队时）先将高置信应用与精选书签秒显于顶栏，
        // 彻底根治搜 chrome/vscode 出现 0.5s 空白转圈的体感断层。
        mb.registerHandler("search.queryLocalInstant", [](const nlohmann::json& params) -> nlohmann::json {
            if (!params.is_object()) {
                return {{"results", nlohmann::json::array()}, {"elapsedMs", 0}};
            }
            const auto qIt = params.find("query");
            if (qIt == params.end() || !qIt->is_string()) {
                return {{"results", nlohmann::json::array()}, {"elapsedMs", 0}};
            }
            const std::string query = qIt->get<std::string>();
            if (query.size() < 2 || query.size() > 256) {
                return {{"results", nlohmann::json::array()}, {"elapsedMs", 0}};
            }
            tools3000::core::StatsManager::instance().recordFeatureUsage("use_sch");
            const auto t0 = std::chrono::steady_clock::now();
            auto pinned = buildLocalFusedResultsShared(
                query, nlohmann::json::array(), /*launcherFirstFallback=*/false, 20u, /*pinnedOnly=*/true, &params);
            const auto elapsed = std::chrono::duration_cast<std::chrono::milliseconds>(
                std::chrono::steady_clock::now() - t0).count();
            return {
                {"results", std::move(pinned)},
                {"elapsedMs", elapsed}
            };
        });

        mb.registerHandler("search.rebuildIndex", [](const nlohmann::json&) -> nlohmann::json {
            nlohmann::json req;
            req["action"] = "rebuild";
            DWORD pipeError = ERROR_SUCCESS;
            auto resp = querySearchService(req.dump(), pipeError);
            if (resp) {
                try {
                    return nlohmann::json::parse(*resp);
                } catch (const nlohmann::json::exception& error) {
                    LOG_WARN("search.rebuildIndex 返回了无效 JSON: {}", error.what());
                }
            }
            return {{"success", false}};
        });

        mb.registerHandler("search.sync", [](const nlohmann::json&) -> nlohmann::json {
            nlohmann::json req;
            req["action"] = "catchup";
            DWORD pipeError = ERROR_SUCCESS;
            auto resp = querySearchService(req.dump(), pipeError, /*autoStart=*/false, 3500);
            if (resp) {
                try {
                    return nlohmann::json::parse(*resp);
                } catch (const nlohmann::json::exception& error) {
                    LOG_WARN("search.sync 返回了无效 JSON: {}", error.what());
                }
            }
            return {{"success", false}};
        });

        registerSearchFolderIndexHandlers(mb, makeFolderIndexBridgeCallbacks());
        registerSearchInteractionHandlers(mb);

        // 只报告状态与实时内存观测，绝不拉起服务（100% DEMAND_START + autoStart=false）。
        mb.registerHandler("search.getServiceStatus", [](const nlohmann::json&) -> nlohmann::json {
            const auto policy = readMemoryPolicyFromConfig();
            const auto scmState = queryScmInstallStateReadOnly();
            const auto ipcStatus = tools3000::search::EverythingIpcBridge::instance().status();
            const bool ipcConfigEnabled = tools3000::core::ConfigManager::instance().get<bool>("/search/everythingIpcCompat", false);
            const bool isPortable = tools3000::core::WinUtils::isPortableMode();
            const bool isElevated = tools3000::core::WinUtils::isCurrentProcessElevated();
            nlohmann::json ipcJson = {
                {"enabled", ipcConfigEnabled},
                {"active", ipcStatus.active},
                {"conflictWithNativeEverything", ipcStatus.conflictWithNativeEverything ||
                    (ipcConfigEnabled && !ipcStatus.active &&
                     tools3000::search::EverythingIpcBridge::isExternalEverythingRunning())},
                {"handledQueries", ipcStatus.handledQueries}
            };
            nlohmann::json offlineResp = {
                {"available", false},
                {"running", false},
                {"workingSetBytes", 0u},
                {"privateBytes", 0u},
                {"memoryMode", policy.memoryMode},
                {"idleTrimMinutes", policy.idleTrimMinutes},
                {"idleStopMinutes", policy.idleStopMinutes},
                {"idleSeconds", 0u},
                {"lastTrimmedAt", 0u},
                {"serviceRunMode", scmState.installed ? "scm_system" : "portable_process"},
                {"indexBackend", "standby"},
                {"mftDriveCount", 0u},
                {"fallbackDriveCount", 0u},
                {"scmServiceInstalled", scmState.installed},
                {"scmBinaryMatches", scmState.binaryPathMatches},
                {"isPortableMode", isPortable}, {"isElevated", isElevated}, {"indexing", false},
                {"excludedDrives", tools3000::search::readIndexExcludeDrivesFromConfig()}, {"volumes", nlohmann::json::array()},
                {"indexedFolderStatuses", tools3000::search::UserFolderIndexWorker::instance().getStatusSnapshotJson()},
                {"everythingIpc", ipcJson}
            };
            if (g_searchPipe.empty() || !isAnySearchPipeReady(1)) {
                return offlineResp;
            }
            DWORD err = ERROR_SUCCESS;
            auto resp = querySearchService(R"({"action":"getMemoryStats"})", err, /*autoStart=*/false, 2000);
            if (!resp || resp->empty()) {
                return offlineResp;
            }
            try {
                auto stats = nlohmann::json::parse(*resp);
                nlohmann::json onlineResp = offlineResp;
                onlineResp["available"] = true;
                onlineResp["running"] = true;
                onlineResp["workingSetBytes"] = stats.value("workingSetBytes", uint64_t{0});
                onlineResp["privateBytes"] = stats.value("privateBytes", uint64_t{0});
                onlineResp["memoryMode"] = normalizeMemoryModeString(stats.value("memoryMode", policy.memoryMode));
                onlineResp["idleTrimMinutes"] = clampIdleTrimMinutesValue(stats.value("idleTrimMinutes", policy.idleTrimMinutes));
                onlineResp["idleStopMinutes"] = clampIdleStopMinutesValue(stats.value("idleStopMinutes", policy.idleStopMinutes));
                onlineResp["idleSeconds"] = stats.value("idleSeconds", uint64_t{0});
                onlineResp["lastTrimmedAt"] = stats.value("lastTrimmedAt", uint64_t{0});
                onlineResp["serviceRunMode"] = stats.value("serviceRunMode", scmState.installed ? std::string("scm_system") : std::string("portable_process"));
                onlineResp["indexBackend"] = stats.value("indexBackend", std::string("mft_usn"));
                onlineResp["mftDriveCount"] = stats.value("mftDriveCount", uint32_t{0});
                onlineResp["fallbackDriveCount"] = stats.value("fallbackDriveCount", uint32_t{0});
                onlineResp["indexing"] = stats.value("indexing", false);
                if (stats.contains("excludedDrives") && stats["excludedDrives"].is_array()) onlineResp["excludedDrives"] = stats["excludedDrives"];
                if (stats.contains("volumes") && stats["volumes"].is_array()) onlineResp["volumes"] = stats["volumes"];
                return onlineResp;
            } catch (...) {
                return offlineResp;
            }
        });

        mb.registerHandler("search.installSystemService", [](const nlohmann::json&) -> nlohmann::json {
            return installSystemSearchServiceOnce();
        });

        // 手动触发搜索服务内存释放（仅对已在线服务生效，autoStart=false，USN 监听保持存活）。
        mb.registerHandler("search.trimMemory", [](const nlohmann::json&) -> nlohmann::json {
            if (g_searchPipe.empty() || !isAnySearchPipeReady(1)) {
                return {
                    {"success", false},
                    {"running", false},
                    {"workingSetBytes", 0u},
                    {"privateBytes", 0u},
                    {"error", "search service is not running"}
                };
            }
            DWORD err = ERROR_SUCCESS;
            auto resp = querySearchService(R"({"action":"trimMemory","manual":true})", err, /*autoStart=*/false, 5000);
            if (!resp || resp->empty()) {
                return {
                    {"success", false},
                    {"running", false},
                    {"workingSetBytes", 0u},
                    {"privateBytes", 0u},
                    {"error", "failed to reach search service"}
                };
            }
            try {
                auto parsed = nlohmann::json::parse(*resp);
                parsed["running"] = true;
                return parsed;
            } catch (...) {
                return {{"success", false}, {"running", true}, {"error", "invalid response"}};
            }
        });

        // 手动停止搜索服务（先刷盘最新 NextUsn 快照再优雅退出归零内存，autoStart=false）。
        mb.registerHandler("search.stopService", [](const nlohmann::json&) -> nlohmann::json {
            tools3000::search::UserFolderIndexWorker::instance().shutdown();
            if (g_searchPipe.empty() || !isAnySearchPipeReady(1)) {
                closeAllPooledPipes();
                g_serviceConfirmedReady.store(false, std::memory_order_release);
                g_serviceSpawnedByUs.store(false, std::memory_order_release);
                g_memoryPolicySynced.store(false, std::memory_order_release);
                return {
                    {"success", true},
                    {"running", false},
                    {"alreadyStopped", true},
                    {"workingSetBytes", 0u},
                    {"privateBytes", 0u}
                };
            }
            DWORD err = ERROR_SUCCESS;
            auto resp = querySearchService(
                R"({"action":"shutdown","saveSnapshot":true})", err, /*autoStart=*/false, 8000);
            closeAllPooledPipes();
            g_serviceConfirmedReady.store(false, std::memory_order_release);
            g_serviceSpawnedByUs.store(false, std::memory_order_release);
            g_memoryPolicySynced.store(false, std::memory_order_release);

            bool snapshotSaved = false;
            if (resp && !resp->empty()) {
                try {
                    const auto parsed = nlohmann::json::parse(*resp);
                    snapshotSaved = parsed.value("snapshotSaved", false);
                } catch (...) {}
            }

            // 等待服务管道关闭（最多 2.4 秒），确保 UI 立即看到已归零停止态
            bool stillRunning = true;
            for (int attempt = 0; attempt < 30; ++attempt) {
                if (!isAnySearchPipeReady(1)) {
                    stillRunning = false;
                    break;
                }
                Sleep(80);
            }
            return {
                {"success", resp.has_value() || !stillRunning},
                {"running", stillRunning},
                {"snapshotSaved", snapshotSaved},
                {"workingSetBytes", 0u},
                {"privateBytes", 0u}
            };
        });

        mb.registerHandler("search.warmup", [](const nlohmann::json&) -> nlohmann::json {
            // warmup 只由 SearchWindow::show 在用户显式唤起搜索时发出。
            // 首次启动后服务常驻，直到 Windows 关机/重启、闲置深度休眠或用户/管理员停止。
            if (!g_searchWindowExplicitlyShown.load()) {
                return {{"available", false}, {"error", "search window was not explicitly shown"}};
            }
            if (!g_searchPipe.empty() && isAnySearchPipeReady(1)) {
                if (!g_memoryPolicySynced.load(std::memory_order_acquire)) {
                    (void)pushMemoryPolicyToRunningService(false);
                }
                tools3000::search::activateUserFolderWorkerIfServiceOnline(makeFolderIndexBridgeCallbacks());
                return {{"available", true}};
            }
            if (!g_warmupInFlight.exchange(true, std::memory_order_acq_rel)) {
                g_warmupWorker.startChained([]() {
                    SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
                    if (ensureSearchServiceRunning()) {
                        (void)pushMemoryPolicyToRunningService(true);
                        tools3000::search::activateUserFolderWorkerIfServiceOnline(makeFolderIndexBridgeCallbacks());
                    }
                    g_warmupInFlight.store(false, std::memory_order_release);
                });
            }
            const bool quickReady = !g_searchPipe.empty() && isAnySearchPipeReady(120);
            return {{"available", quickReady}, {"warming", !quickReady}};
        });

        mb.registerHandler("search.windowShown", [](const nlohmann::json&) -> nlohmann::json {
            g_searchWindowExplicitlyShown.store(true);
            // 仅预热进程内离线应用索引（零跨进程 IPC，严格遵守 DEMAND_START 搜索服务生命周期契约）
            tools3000::search::InstalledAppIndex::instance().warmupAsync();
            return {{"success", true}};
        });

        auto dispatchCancelFast = []() {
            // 取消指令绝不进入 4 线程共享 WorkerPool 排队，直接走独立快车道毫秒直达搜索服务
            std::thread([]() {
                DWORD error = 0;
                querySearchService(R"({"action":"cancel"})", error, false, 1500);
            }).detach();
        };

        mb.registerHandler("search.windowHidden", [dispatchCancelFast, dispatchCloseViewportFast](const nlohmann::json&) -> nlohmann::json {
            dispatchCancelFast();
            dispatchCloseViewportFast(0u);
            return {{"success", true}};
        });

        mb.registerHandler("search.cancel", [dispatchCancelFast](const nlohmann::json&) -> nlohmann::json {
            dispatchCancelFast();
            return {{"success", true}};
        });

        mb.registerHandler("search.getIndexGeneration", [](const nlohmann::json&) -> nlohmann::json {
            // 严格只读探测，绝不拉起未运行的搜索服务 (100% DEMAND_START + autoStart=false)
            if (g_searchPipe.empty() || !isAnySearchPipeReady(1)) {
                return {{"success", false}, {"running", false}, {"ready", false}, {"indexGeneration", 0u}};
            }
            DWORD err = ERROR_SUCCESS;
            auto resp = querySearchService(R"({"action":"getIndexGeneration"})", err, /*autoStart=*/false, 800);
            if (!resp || resp->empty()) {
                return {{"success", false}, {"running", false}, {"ready", false}, {"indexGeneration", 0u}};
            }
            try {
                auto parsed = nlohmann::json::parse(*resp);
                return {
                    {"success", parsed.value("success", true)},
                    {"running", parsed.value("running", true)},
                    {"ready", parsed.value("ready", true)},
                    {"indexGeneration", parsed.value("indexGeneration", uint64_t{0})},
                    {"totalIndexedFiles", parsed.value("totalIndexedFiles", uint64_t{0})}
                };
            } catch (...) {
                return {{"success", false}, {"running", false}, {"ready", false}, {"indexGeneration", 0u}};
            }
        });

        mb.registerHandler("search.getSettings", [](const nlohmann::json&) -> nlohmann::json {
            auto& cfg = tools3000::core::ConfigManager::instance();
            std::string hotkey = cfg.get<std::string>("/hotkeys/Toggle Search", "Alt+Space");
            std::string folderHotkey = cfg.get<std::string>("/hotkeys/Search In Current Folder", "");
            bool takeoverWinS = cfg.get<bool>("/search/takeoverWinS", false);
            const std::string rawPreviewShortcut = cfg.get<std::string>(
                "/search/previewShortcut", tools3000::core::kDefaultSearchPreviewShortcut);
            const bool previewShortcutCustomized = cfg.get<bool>("/search/previewShortcutCustomized", false);
            std::string previewShortcut = tools3000::core::resolveEffectiveSearchPreviewShortcut(
                rawPreviewShortcut, hotkey, previewShortcutCustomized);
            int maxResults = cfg.get<int>("/search/maxResults", 0);
            std::string defaultCategory = tools3000::search::normalizeDefaultSearchCategory(
                cfg.get<std::string>("/search/defaultCategory", "all"));
            bool caseSensitive = cfg.get<bool>("/search/caseSensitive", false);
            bool matchPath = cfg.get<bool>("/search/matchPath", false);
            bool pinyinEnabled = tools3000::search::resolveEffectivePinyinEnabled(cfg);
            std::string enabledDrives = cfg.get<std::string>("/search/enabledDrives", "");
            std::string excludePatterns = cfg.get<std::string>("/search/excludePatterns", "$Recycle.Bin,System Volume Information,node_modules,.git,__pycache__");
            bool excludeHidden = cfg.get<bool>("/search/excludeHidden", false);
            bool excludeSystem = cfg.get<bool>("/search/excludeSystem", false);
            bool excludeSystemMetadata = readExcludeSystemMetadataFromConfig();
            bool autoBypassFullscreen = cfg.get<bool>("/search/autoBypassFullscreen", true);
            bool hideOnBlur = cfg.get<bool>("/search/hideOnBlur", false);
            bool hideOnOpen = cfg.get<bool>("/search/hideOnOpen", false);
            bool clearQueryOnShow = cfg.get<bool>("/search/clearQueryOnShow", false);
            bool autoScopeActiveFolder = cfg.get<bool>("/search/autoScopeActiveFolder", false);
            bool explorerTypeToSearch = cfg.get<bool>("/search/explorerTypeToSearch", false);
            bool contextMenuFolderSearch = tools3000::core::ShellIntegrationManager::isActionEnabled(
                tools3000::core::ShellContextAction::SearchFolder);
            bool catDoc = cfg.get<bool>("/search/contentCategory_doc", true);
            bool catCode = cfg.get<bool>("/search/contentCategory_code", true);
            bool catDesign = cfg.get<bool>("/search/contentCategory_design", true);
            bool catArchive = cfg.get<bool>("/search/contentCategory_archive", true);
            std::string iconStyle = cfg.get<std::string>("/search/iconStyle", "native");
            bool includeBookmarks = cfg.get<bool>("/search/includeBookmarks", true);
            bool enableAppsAndCommands = cfg.get<bool>("/search/enableAppsAndCommands", true);
            bool liveRefreshEnabled = cfg.get<bool>("/search/liveRefreshEnabled", true);
            std::string rankingProfile = tools3000::search::rankingProfileToString(
                tools3000::search::parseRankingProfile(
                    cfg.get<std::string>("/search/rankingProfile", "balanced_frecency")));
            const auto resultTypeOrder = readResultTypeOrderFromConfig();
            const auto disabledResultTypes = readDisabledResultTypesFromConfig();
            auto webSearchCfg = readWebSearchConfigFromConfig();
            const auto memPolicy = readMemoryPolicyFromConfig();
            const auto portableAppDirs = tools3000::search::readPortableAppDirsFromConfig();
            const auto customShortcutDirs = tools3000::search::readCustomShortcutDirsFromConfig();
            const size_t customShortcutIndexedCount =
                tools3000::search::InstalledAppIndex::instance().customShortcutCount();
            bool externalApiEnabled = cfg.get<bool>("/search/externalApiEnabled", false);
            bool everythingIpcCompat = cfg.get<bool>("/search/everythingIpcCompat", false);
            std::string externalApiExcludePaths = cfg.get<std::string>("/search/externalApiExcludePaths", "");
            std::string externalApiAllowedRoots = cfg.get<std::string>("/search/externalApiAllowedRoots", "");

            nlohmann::json uiPreferences = cfg.get<nlohmann::json>("/search/uiPreferences", nlohmann::json::object());
            if (!uiPreferences.is_object()) {
                uiPreferences = nlohmann::json::object();
            }

            std::string defaultSearchMode = cfg.get<std::string>("/search/defaultSearchMode", "");
            if (defaultSearchMode != "name" && defaultSearchMode != "both" && defaultSearchMode != "content") {
                const std::string uiMode = uiPreferences.value("searchMode", "name");
                defaultSearchMode = (uiMode == "name" || uiMode == "both" || uiMode == "content") ? uiMode : "name";
            }
            // 一次性幂等迁移（按需全文黄金法则）：历史配置中遗留的 "both"（每次输入强制扫磁盘正文导致卡顿与 500 条截断）
            // 自动升级回默认极速 "name"（仅显式点「全文」标签/输入 content:/点击「搜正文」时扫正文）；
            // 迁移完成后或用户在设置中显式保存检索模式后，将 100% 尊重并持久保留。
            if (!cfg.get<bool>("/search/explicitContentOnlyV1Migrated", false)) {
                nlohmann::json migPatch = {{"explicitContentOnlyV1Migrated", true}};
                if (defaultSearchMode == "both" || uiPreferences.value("searchMode", "") == "both") {
                    defaultSearchMode = "name";
                    uiPreferences["searchMode"] = "name";
                    migPatch["defaultSearchMode"] = "name";
                    migPatch["uiPreferences"] = {{"searchMode", "name"}};
                }
                (void)cfg.mergePatch({{"search", migPatch}}, "/search");
            }

            const auto customExcludedPaths = getCustomExcludedPathsFromConfig();
            const auto customExcludedFilePatterns = getCustomExcludedFilePatternsFromConfig();
            const auto customFormats = getCustomContentExtsFromConfig();
            const auto disabledFormats = getDisabledContentExtsFromConfig();
            const auto bmFilterCfg = readBookmarkFilterFromConfig();
            nlohmann::json discoveredBrowsersJson = nlohmann::json::array();
            for (const auto& bs : tools3000::search::BrowserBookmarkIndex::instance().getDiscoveredBrowsersSummary()) {
                discoveredBrowsersJson.push_back({
                    {"browser", bs.browser},
                    {"count", bs.count}
                });
            }

            bool excludeGitAndModules = true;
            if (cfg.has("/search/excludeGitAndModules")) {
                excludeGitAndModules = cfg.get<bool>("/search/excludeGitAndModules", true);
            } else if (uiPreferences.contains("excludeGitAndModules") &&
                       uiPreferences["excludeGitAndModules"].is_boolean()) {
                excludeGitAndModules = uiPreferences["excludeGitAndModules"].get<bool>();
            }

            nlohmann::json pinnedSearches = nlohmann::json::array();
            if (uiPreferences.contains("pinnedSearches") && uiPreferences["pinnedSearches"].is_array()) {
                pinnedSearches = tools3000::search::sanitizePinnedSearchesJson(
                    uiPreferences["pinnedSearches"], 48u);
            } else if (cfg.has("/search/pinnedSearches")) {
                pinnedSearches = tools3000::search::sanitizePinnedSearchesJson(
                    cfg.get<nlohmann::json>("/search/pinnedSearches", nlohmann::json::array()), 48u);
            }

            nlohmann::json pinnedItems = tools3000::search::annotatePinnedItemsMissingStatus(
                tools3000::search::sanitizePinnedItemsJson(
                    cfg.get<nlohmann::json>("/search/pinnedItems", nlohmann::json::array())));
            const nlohmann::json pinnedCategories = tools3000::search::sanitizePinnedCategoriesJson(
                cfg.get<nlohmann::json>("/search/pinnedCategories", nlohmann::json::array()));
            const std::string pinnedSortMode = tools3000::search::normalizePinnedSortMode(
                cfg.get<std::string>("/search/pinnedSortMode", "manual"));
            const std::vector<std::string> homeSectionOrder = tools3000::search::normalizeHomeSectionOrder(
                uiPreferences.contains("homeSectionOrder")
                    ? uiPreferences["homeSectionOrder"]
                    : cfg.get<nlohmann::json>("/search/homeSectionOrder", nlohmann::json::array()));
            const bool showPinnedItemsOnEmpty = uiPreferences.contains("showPinnedItemsOnEmpty") &&
                    uiPreferences["showPinnedItemsOnEmpty"].is_boolean()
                ? uiPreferences["showPinnedItemsOnEmpty"].get<bool>()
                : true;
            const auto hiddenCategories = uiPreferences.contains("hiddenCategories")
                ? normalizeHiddenCategoriesJson(uiPreferences["hiddenCategories"])
                : normalizeHiddenCategoriesJson(cfg.get<nlohmann::json>("/search/hiddenCategories", nlohmann::json::array()));
            const bool stylePresetChosen = uiPreferences.contains("stylePresetChosen") &&
                    uiPreferences["stylePresetChosen"].is_boolean()
                ? uiPreferences["stylePresetChosen"].get<bool>()
                : false;

            // 全新安装默认 "quick_launch"（0ms 秒开契合 DEMAND_START）；老用户已落盘的 emptyQueryMode/emptyQueryShowAll/showAllOnEmpty 保持不篡改
            std::string emptyQueryMode;
            if (uiPreferences.contains("emptyQueryMode") && uiPreferences["emptyQueryMode"].is_string()) {
                emptyQueryMode = normalizeEmptyQueryModeStr(uiPreferences["emptyQueryMode"].get<std::string>());
            }
            if (emptyQueryMode.empty() && cfg.has("/search/emptyQueryMode")) {
                emptyQueryMode = normalizeEmptyQueryModeStr(cfg.get<std::string>("/search/emptyQueryMode", ""));
            }
            bool emptyQueryShowAll = false;
            if (!emptyQueryMode.empty()) {
                emptyQueryShowAll = (emptyQueryMode == "all_files");
            } else if (uiPreferences.contains("emptyQueryShowAll") && uiPreferences["emptyQueryShowAll"].is_boolean()) {
                emptyQueryShowAll = uiPreferences["emptyQueryShowAll"].get<bool>();
                emptyQueryMode = emptyQueryShowAll ? "all_files" : "quick_launch";
            } else if (uiPreferences.contains("showAllOnEmpty") && uiPreferences["showAllOnEmpty"].is_boolean()) {
                emptyQueryShowAll = uiPreferences["showAllOnEmpty"].get<bool>();
                emptyQueryMode = emptyQueryShowAll ? "all_files" : "quick_launch";
            } else if (cfg.has("/search/showAllOnEmpty")) {
                emptyQueryShowAll = cfg.get<bool>("/search/showAllOnEmpty", false);
                emptyQueryMode = emptyQueryShowAll ? "all_files" : "quick_launch";
            } else {
                emptyQueryMode = "quick_launch";
                emptyQueryShowAll = false;
            }

            std::string defaultPinnedSearchId;
            if (cfg.has("/search/defaultPinnedSearchId")) {
                defaultPinnedSearchId = cfg.get<std::string>("/search/defaultPinnedSearchId", "");
            } else if (uiPreferences.contains("defaultPinnedSearchId") &&
                       uiPreferences["defaultPinnedSearchId"].is_string()) {
                defaultPinnedSearchId = uiPreferences["defaultPinnedSearchId"].get<std::string>();
            }
            defaultPinnedSearchId = tools3000::search::resolveEffectiveDefaultPinnedSearchId(
                defaultPinnedSearchId, pinnedSearches);

            if (!uiPreferences.contains("searchMode")) {
                uiPreferences["searchMode"] = defaultSearchMode;
            }
            uiPreferences["defaultCategory"] = defaultCategory;
            uiPreferences["defaultPinnedSearchId"] = defaultPinnedSearchId;
            uiPreferences["maxResultLimit"] = maxResults;
            uiPreferences["excludeHidden"] = excludeHidden;
            uiPreferences["excludeSystemMetadata"] = excludeSystemMetadata;
            uiPreferences["excludeGitAndModules"] = excludeGitAndModules;
            uiPreferences["hiddenCategories"] = hiddenCategories;
            uiPreferences["stylePresetChosen"] = stylePresetChosen;
            uiPreferences["emptyQueryMode"] = emptyQueryMode;
            uiPreferences["emptyQueryShowAll"] = emptyQueryShowAll;
            uiPreferences["pinnedSearches"] = pinnedSearches;
            uiPreferences["pinnedItems"] = pinnedItems;
            uiPreferences["pinnedCategories"] = pinnedCategories;
            uiPreferences["pinnedSortMode"] = pinnedSortMode;
            uiPreferences["showPinnedItemsOnEmpty"] = showPinnedItemsOnEmpty;
            uiPreferences["homeSectionOrder"] = homeSectionOrder;
            uiPreferences["customExcludedPaths"] = customExcludedPaths;
            uiPreferences["customExcludedFilePatterns"] = customExcludedFilePatterns;
            uiPreferences["customContentFormats"] = customFormats;
            uiPreferences["disabledContentFormats"] = disabledFormats;

            const auto region = tools3000::core::regions::snapshot(
                cfg.get<std::string>("/general/regionPreference", "auto"),
                tools3000::core::UiI18n::getEffectiveLanguageTag());
            return {
                {"resolvedRegion", region.resolved()},
                // 保留字段以兼容旧 UI/API，服务生命周期仍严格遵循 DEMAND_START。
                {"residentInBackground", memPolicy.memoryMode != "idle_stop"},
                {"keepServiceRunning", memPolicy.memoryMode != "idle_stop"},
                {"memoryMode", memPolicy.memoryMode},
                {"idleTrimMinutes", memPolicy.idleTrimMinutes},
                {"idleStopMinutes", memPolicy.idleStopMinutes},
                {"stopServiceOnExit", memPolicy.stopServiceOnExit},
                {"keepWindowResident", cfg.get<bool>("/search/keepWindowResident", false)},
                {"enableAppsAndCommands", enableAppsAndCommands},
                {"liveRefreshEnabled", liveRefreshEnabled},
                {"rankingProfile", rankingProfile},
                {"resultTypeOrder", resultTypeOrder},
                {"disabledResultTypes", disabledResultTypes},
                {"webSearch", std::move(webSearchCfg)},
                {"portableAppDirs", portableAppDirs},
                {"customShortcutDirs", customShortcutDirs},
                {"customShortcutIndexedCount", customShortcutIndexedCount},
                {"hotkey", hotkey},
                {"folderHotkey", folderHotkey},
                {"takeoverWinS", takeoverWinS},
                {"previewShortcut", previewShortcut},
                {"previewShortcutCustomized", previewShortcutCustomized},
                {"maxResults", maxResults},
                {"defaultCategory", defaultCategory},
                {"defaultPinnedSearchId", defaultPinnedSearchId},
                {"defaultSearchMode", defaultSearchMode},
                {"caseSensitive", caseSensitive},
                {"matchPath", matchPath},
                {"pinyinEnabled", pinyinEnabled},
                {"enabledDrives", enabledDrives},
                {"indexExcludeDrives", tools3000::search::readIndexExcludeDrivesFromConfig()},
                {"indexedFolders", tools3000::search::indexedFoldersToJson(tools3000::search::readIndexedFoldersFromConfig())},
                {"excludePatterns", excludePatterns},
                {"customExcludedPaths", customExcludedPaths},
                {"customExcludedFilePatterns", customExcludedFilePatterns},
                {"excludeHidden", excludeHidden},
                {"excludeSystem", excludeSystem},
                {"excludeSystemMetadata", excludeSystemMetadata},
                {"excludeGitAndModules", excludeGitAndModules},
                {"pinnedSearches", std::move(pinnedSearches)},
                {"pinnedItems", std::move(pinnedItems)},
                {"pinnedCategories", pinnedCategories},
                {"pinnedSortMode", pinnedSortMode},
                {"homeSectionOrder", homeSectionOrder},
                {"autoBypassFullscreen", autoBypassFullscreen},
                {"hideOnBlur", hideOnBlur},
                {"hideOnOpen", hideOnOpen},
                {"clearQueryOnShow", clearQueryOnShow},
                {"autoScopeActiveFolder", autoScopeActiveFolder},
                {"explorerTypeToSearch", explorerTypeToSearch},
                {"contextMenuFolderSearch", contextMenuFolderSearch},
                {"iconStyle", iconStyle},
                {"includeBookmarks", includeBookmarks},
                {"excludedBookmarkBrowsers", bmFilterCfg.excludedBrowsers},
                {"excludedBookmarkFolders", bmFilterCfg.excludedFolders},
                {"discoveredBookmarkBrowsers", std::move(discoveredBrowsersJson)},
                {"externalApiEnabled", externalApiEnabled},
                {"everythingIpcCompat", everythingIpcCompat},
                {"externalApiExcludePaths", externalApiExcludePaths},
                {"externalApiAllowedRoots", externalApiAllowedRoots},
                {"contentCategory_doc", catDoc},
                {"contentCategory_code", catCode},
                {"contentCategory_design", catDesign},
                {"contentCategory_archive", catArchive},
                {"contentExtensions", customFormats},
                {"customContentFormats", customFormats},
                {"disabledContentFormats", disabledFormats},
                {"uiPreferences", std::move(uiPreferences)}
            };
        });

        auto saveSearchSettingsHandler = [](const nlohmann::json& params) -> nlohmann::json {
            if (!params.is_object()) {
                return {{"success", false}, {"error", "params must be an object"}};
            }
            auto& cfg = tools3000::core::ConfigManager::instance();
            nlohmann::json patch = nlohmann::json::object();
            nlohmann::json searchPatch = nlohmann::json::object();
            nlohmann::json uiPrefPatch = nlohmann::json::object();
            bool hasEnabledDrivesUpdate = false;
            bool hasIndexExcludeDrivesUpdate = false;
            bool hasIndexedFoldersUpdate = false;
            bool hasMemoryPolicyUpdate = false;
            bool hasPortableDirsUpdate = false;
            bool hasCustomShortcutDirsUpdate = false;
            bool hasDefaultCategoryUpdate = false;
            bool hasDefaultPinnedSearchIdUpdate = false;
            std::string updatedDefaultPinnedSearchId;
            bool hasPinnedSearchesUpdate = false;
            nlohmann::json updatedPinnedSearches = nlohmann::json::array();
            std::string updatedEnabledDrives;
            std::vector<std::string> updatedPortableDirs;
            std::vector<std::string> updatedCustomShortcutDirs;
            std::vector<tools3000::search::IndexedFolderConfig> updatedIndexedFolders;

            // 1-2. 原子校验与重绑搜索域热键、Takeover Win+S 独立接管开关与预览快捷键（失败全量回滚）
            tools3000::search::SearchHotkeySettingsTransaction hotkeyTx;
            if (const auto err = hotkeyTx.validateAndApply(params, cfg, patch, searchPatch)) {
                return *err;
            }
            if (params.contains("maxResults") && params["maxResults"].is_number()) {
                const int mr = params["maxResults"].get<int>();
                searchPatch["maxResults"] = mr;
                uiPrefPatch["maxResultLimit"] = mr;
            }
            if (params.contains("defaultCategory") && params["defaultCategory"].is_string()) {
                const std::string cat = tools3000::search::normalizeDefaultSearchCategory(
                    params["defaultCategory"].get<std::string>());
                searchPatch["defaultCategory"] = cat;
                uiPrefPatch["defaultCategory"] = cat;
                hasDefaultCategoryUpdate = true;
            }
            if (params.contains("defaultPinnedSearchId") && params["defaultPinnedSearchId"].is_string()) {
                updatedDefaultPinnedSearchId = tools3000::search::normalizeDefaultPinnedSearchId(
                    params["defaultPinnedSearchId"].get<std::string>());
                searchPatch["defaultPinnedSearchId"] = updatedDefaultPinnedSearchId;
                uiPrefPatch["defaultPinnedSearchId"] = updatedDefaultPinnedSearchId;
                hasDefaultPinnedSearchIdUpdate = true;
            }
            if (params.contains("defaultSearchMode") && params["defaultSearchMode"].is_string()) {
                const std::string mode = params["defaultSearchMode"].get<std::string>();
                if (mode == "name" || mode == "both" || mode == "content") {
                    searchPatch["defaultSearchMode"] = mode;
                    searchPatch["explicitContentOnlyV1Migrated"] = true;
                    uiPrefPatch["searchMode"] = mode;
                }
            }
            if (params.contains("caseSensitive") && params["caseSensitive"].is_boolean()) {
                searchPatch["caseSensitive"] = params["caseSensitive"].get<bool>();
            }
            if (params.contains("matchPath") && params["matchPath"].is_boolean()) {
                searchPatch["matchPath"] = params["matchPath"].get<bool>();
            }
            if (params.contains("pinyinEnabled") && params["pinyinEnabled"].is_boolean()) {
                searchPatch["pinyinEnabled"] = params["pinyinEnabled"].get<bool>();
            }
            if (params.contains("enabledDrives") && params["enabledDrives"].is_string()) {
                updatedEnabledDrives = params["enabledDrives"].get<std::string>();
                searchPatch["enabledDrives"] = updatedEnabledDrives;
                hasEnabledDrivesUpdate = true;
            }
            if (params.contains("indexExcludeDrives")) {
                searchPatch["indexExcludeDrives"] = tools3000::search::normalizeDriveLettersJson(params["indexExcludeDrives"]);
                hasIndexExcludeDrivesUpdate = true;
            }
            if (params.contains("indexedFolders") && params["indexedFolders"].is_array()) {
                updatedIndexedFolders = tools3000::search::parseAndSanitizeIndexedFoldersJson(params["indexedFolders"]);
                searchPatch["indexedFolders"] = tools3000::search::indexedFoldersToJson(updatedIndexedFolders);
                hasIndexedFoldersUpdate = true;
            }
            if (params.contains("excludePatterns") && params["excludePatterns"].is_string()) {
                searchPatch["excludePatterns"] = params["excludePatterns"].get<std::string>();
            }
            if (params.contains("customExcludedPaths")) {
                const auto cleanPaths = normalizeExcludedPathListJson(params["customExcludedPaths"]);
                searchPatch["customExcludedPaths"] = cleanPaths;
                uiPrefPatch["customExcludedPaths"] = cleanPaths;
            }
            if (params.contains("customExcludedFilePatterns")) {
                const auto cleanFilePats = normalizeExcludedFilePatternListJson(params["customExcludedFilePatterns"]);
                searchPatch["customExcludedFilePatterns"] = cleanFilePats;
                uiPrefPatch["customExcludedFilePatterns"] = cleanFilePats;
            }
            if (params.contains("excludeHidden") && params["excludeHidden"].is_boolean()) {
                const bool exHidden = params["excludeHidden"].get<bool>();
                searchPatch["excludeHidden"] = exHidden;
                uiPrefPatch["excludeHidden"] = exHidden;
            }
            if (params.contains("excludeSystem") && params["excludeSystem"].is_boolean()) {
                searchPatch["excludeSystem"] = params["excludeSystem"].get<bool>();
            }
            if (params.contains("excludeSystemMetadata") && params["excludeSystemMetadata"].is_boolean()) {
                const bool exSysMeta = params["excludeSystemMetadata"].get<bool>();
                searchPatch["excludeSystemMetadata"] = exSysMeta;
                uiPrefPatch["excludeSystemMetadata"] = exSysMeta;
            }
            if (params.contains("excludeGitAndModules") && params["excludeGitAndModules"].is_boolean()) {
                const bool exGit = params["excludeGitAndModules"].get<bool>();
                searchPatch["excludeGitAndModules"] = exGit;
                uiPrefPatch["excludeGitAndModules"] = exGit;
            }
            if (params.contains("pinnedSearches") && params["pinnedSearches"].is_array()) {
                updatedPinnedSearches =
                    tools3000::search::sanitizePinnedSearchesJson(params["pinnedSearches"], 48u);
                uiPrefPatch["pinnedSearches"] = updatedPinnedSearches;
                hasPinnedSearchesUpdate = true;
            }
            if (params.contains("pinnedItems") && params["pinnedItems"].is_array()) {
                const auto cleanItems = tools3000::search::sanitizePinnedItemsJson(params["pinnedItems"]);
                searchPatch["pinnedItems"] = cleanItems;
                uiPrefPatch["pinnedItems"] = cleanItems;
            }
            if (params.contains("pinnedCategories") && params["pinnedCategories"].is_array()) {
                const auto cleanCats = tools3000::search::sanitizePinnedCategoriesJson(params["pinnedCategories"]);
                searchPatch["pinnedCategories"] = cleanCats;
                uiPrefPatch["pinnedCategories"] = cleanCats;
            }
            if (params.contains("pinnedSortMode") && params["pinnedSortMode"].is_string()) {
                const auto cleanSort = tools3000::search::normalizePinnedSortMode(params["pinnedSortMode"].get<std::string>());
                searchPatch["pinnedSortMode"] = cleanSort;
                uiPrefPatch["pinnedSortMode"] = cleanSort;
            }
            if (params.contains("homeSectionOrder") && params["homeSectionOrder"].is_array()) {
                const auto cleanOrder = tools3000::search::normalizeHomeSectionOrder(params["homeSectionOrder"]);
                searchPatch["homeSectionOrder"] = cleanOrder;
                uiPrefPatch["homeSectionOrder"] = cleanOrder;
            }
            if (params.contains("contentCategory_doc") && params["contentCategory_doc"].is_boolean()) {
                searchPatch["contentCategory_doc"] = params["contentCategory_doc"].get<bool>();
            }
            if (params.contains("contentCategory_code") && params["contentCategory_code"].is_boolean()) {
                searchPatch["contentCategory_code"] = params["contentCategory_code"].get<bool>();
            }
            if (params.contains("contentCategory_design") && params["contentCategory_design"].is_boolean()) {
                searchPatch["contentCategory_design"] = params["contentCategory_design"].get<bool>();
            }
            if (params.contains("contentCategory_archive") && params["contentCategory_archive"].is_boolean()) {
                searchPatch["contentCategory_archive"] = params["contentCategory_archive"].get<bool>();
            }
            bool hasAutoBypassFullscreenUpdate = false;
            bool updatedAutoBypassFullscreen = true;
            if (params.contains("autoBypassFullscreen") && params["autoBypassFullscreen"].is_boolean()) {
                updatedAutoBypassFullscreen = params["autoBypassFullscreen"].get<bool>();
                searchPatch["autoBypassFullscreen"] = updatedAutoBypassFullscreen;
                hasAutoBypassFullscreenUpdate = true;
            }
            if (params.contains("hideOnBlur") && params["hideOnBlur"].is_boolean()) {
                searchPatch["hideOnBlur"] = params["hideOnBlur"].get<bool>();
            }
            if (params.contains("hideOnOpen") && params["hideOnOpen"].is_boolean()) {
                searchPatch["hideOnOpen"] = params["hideOnOpen"].get<bool>();
            }
            if (params.contains("clearQueryOnShow") && params["clearQueryOnShow"].is_boolean()) {
                searchPatch["clearQueryOnShow"] = params["clearQueryOnShow"].get<bool>();
            }
            if (params.contains("autoScopeActiveFolder") && params["autoScopeActiveFolder"].is_boolean()) {
                searchPatch["autoScopeActiveFolder"] = params["autoScopeActiveFolder"].get<bool>();
            }
            bool hasExplorerTypeToSearchUpdate = false;
            bool updatedExplorerTypeToSearch = false;
            if (params.contains("explorerTypeToSearch") && params["explorerTypeToSearch"].is_boolean()) {
                updatedExplorerTypeToSearch = params["explorerTypeToSearch"].get<bool>();
                searchPatch["explorerTypeToSearch"] = updatedExplorerTypeToSearch;
                hasExplorerTypeToSearchUpdate = true;
            }
            bool hasContextMenuFolderSearchUpdate = false;
            bool updatedContextMenuFolderSearch = false;
            const bool prevContextMenuFolderSearch =
                tools3000::core::ShellIntegrationManager::isActionEnabled(
                    tools3000::core::ShellContextAction::SearchFolder);
            if (params.contains("contextMenuFolderSearch") && params["contextMenuFolderSearch"].is_boolean()) {
                updatedContextMenuFolderSearch = params["contextMenuFolderSearch"].get<bool>();
                searchPatch["contextMenuFolderSearch"] = updatedContextMenuFolderSearch;
                hasContextMenuFolderSearchUpdate = true;
            }
            if (params.contains("iconStyle") && params["iconStyle"].is_string()) {
                searchPatch["iconStyle"] = params["iconStyle"].get<std::string>();
            }
            if (params.contains("excludedBookmarkBrowsers") && params["excludedBookmarkBrowsers"].is_array()) {
                searchPatch["excludedBookmarkBrowsers"] =
                    normalizeStringListJson(params["excludedBookmarkBrowsers"], 32);
            }
            if (params.contains("excludedBookmarkFolders") && params["excludedBookmarkFolders"].is_array()) {
                searchPatch["excludedBookmarkFolders"] =
                    normalizeStringListJson(params["excludedBookmarkFolders"], 64);
            }
            if (params.contains("liveRefreshEnabled") && params["liveRefreshEnabled"].is_boolean()) {
                searchPatch["liveRefreshEnabled"] = params["liveRefreshEnabled"].get<bool>();
            }
            const bool hasExplicitResultTypeOrder =
                params.contains("resultTypeOrder") && params["resultTypeOrder"].is_array();
            if (params.contains("rankingProfile") && params["rankingProfile"].is_string()) {
                const auto parsedProfile = parseRankingProfileWithAliases(
                    params["rankingProfile"].get<std::string>());
                searchPatch["rankingProfile"] = tools3000::search::rankingProfileToString(parsedProfile);
                if (!hasExplicitResultTypeOrder) {
                    searchPatch["resultTypeOrder"] =
                        tools3000::search::defaultResultTypeOrderForProfile(parsedProfile);
                }
            }
            if (hasExplicitResultTypeOrder) {
                searchPatch["resultTypeOrder"] =
                    tools3000::search::normalizeResultTypeOrder(params["resultTypeOrder"]);
            }
            {
                tools3000::search::ResultTypeSyncState curSyncState;
                curSyncState.disabledResultTypes = readDisabledResultTypesFromConfig();
                curSyncState.includeBookmarks = cfg.get<bool>("/search/includeBookmarks", true);
                curSyncState.enableAppsAndCommands = cfg.get<bool>("/search/enableAppsAndCommands", true);
                curSyncState.webSearch = readWebSearchConfigFromConfig();

                nlohmann::json sanitizedIncomingWeb;
                const nlohmann::json* incomingWebPtr = nullptr;
                if (params.contains("webSearch") && params["webSearch"].is_object()) {
                    nlohmann::json mergedWeb = curSyncState.webSearch;
                    for (const auto& [wk, wv] : params["webSearch"].items()) {
                        mergedWeb[wk] = wv;
                    }
                    sanitizedIncomingWeb = sanitizeWebSearchConfigJson(mergedWeb);
                    incomingWebPtr = &sanitizedIncomingWeb;
                }

                const auto syncPatch = tools3000::search::reconcileSearchResultTypeSettings(
                    curSyncState, params, incomingWebPtr);
                if (syncPatch.hasDisabledResultTypes) {
                    searchPatch["disabledResultTypes"] = syncPatch.disabledResultTypes;
                }
                if (syncPatch.hasIncludeBookmarks) {
                    searchPatch["includeBookmarks"] = syncPatch.includeBookmarks;
                }
                if (syncPatch.hasEnableAppsAndCommands) {
                    searchPatch["enableAppsAndCommands"] = syncPatch.enableAppsAndCommands;
                }
                if (syncPatch.hasWebSearch) {
                    searchPatch["webSearch"] = syncPatch.webSearch;
                }
            }
            bool hasKeepWindowResidentUpdate = false;
            bool updatedKeepWindowResident = false;
            if (params.contains("keepWindowResident") && params["keepWindowResident"].is_boolean()) {
                updatedKeepWindowResident = params["keepWindowResident"].get<bool>();
                searchPatch["keepWindowResident"] = updatedKeepWindowResident;
                hasKeepWindowResidentUpdate = true;
            }
            if (params.contains("memoryMode") && params["memoryMode"].is_string()) {
                searchPatch["memoryMode"] = normalizeMemoryModeString(params["memoryMode"].get<std::string>());
                hasMemoryPolicyUpdate = true;
            }
            if (params.contains("idleTrimMinutes") && params["idleTrimMinutes"].is_number()) {
                searchPatch["idleTrimMinutes"] = clampIdleTrimMinutesValue(params["idleTrimMinutes"].get<int>());
                hasMemoryPolicyUpdate = true;
            }
            if (params.contains("idleStopMinutes") && params["idleStopMinutes"].is_number()) {
                searchPatch["idleStopMinutes"] = clampIdleStopMinutesValue(params["idleStopMinutes"].get<int>());
                hasMemoryPolicyUpdate = true;
            }
            if (params.contains("stopServiceOnExit") && params["stopServiceOnExit"].is_boolean()) {
                searchPatch["stopServiceOnExit"] = params["stopServiceOnExit"].get<bool>();
            }
            if (params.contains("portableAppDirs")) {
                std::vector<std::string> rawDirs;
                if (params["portableAppDirs"].is_array()) {
                    for (const auto& item : params["portableAppDirs"]) {
                        if (item.is_string()) {
                            std::string d = item.get<std::string>();
                            if (!d.empty() && rawDirs.size() < 32) {
                                rawDirs.push_back(std::move(d));
                            }
                        }
                    }
                } else if (params["portableAppDirs"].is_string()) {
                    const auto& text = params["portableAppDirs"].get_ref<const std::string&>();
                    size_t start = 0;
                    while (start <= text.size() && rawDirs.size() < 32) {
                        const size_t sep = text.find_first_of(";\r\n", start);
                        std::string_view part = (sep == std::string::npos)
                            ? std::string_view(text).substr(start)
                            : std::string_view(text).substr(start, sep - start);
                        while (!part.empty() && (part.front() == ' ' || part.front() == '\t')) part.remove_prefix(1);
                        while (!part.empty() && (part.back() == ' ' || part.back() == '\t')) part.remove_suffix(1);
                        if (!part.empty()) {
                            rawDirs.emplace_back(part);
                        }
                        if (sep == std::string::npos) break;
                        start = sep + 1;
                    }
                }
                searchPatch["portableAppDirs"] = rawDirs;
                updatedPortableDirs.reserve(rawDirs.size());
                for (const auto& d : rawDirs) {
                    updatedPortableDirs.push_back(expandClientUserEnvUtf8(
                        d, tools3000::service::search_limits::MaxPathUtf8Bytes));
                }
                hasPortableDirsUpdate = true;
            }
            if (params.contains("customShortcutDirs")) {
                const auto rawCustomDirs = tools3000::search::normalizeCustomShortcutDirs(params["customShortcutDirs"]);
                searchPatch["customShortcutDirs"] = rawCustomDirs;
                nlohmann::json expandedJson = nlohmann::json::array();
                for (const auto& d : rawCustomDirs) {
                    expandedJson.push_back(expandClientUserEnvUtf8(
                        d, tools3000::service::search_limits::MaxPathUtf8Bytes));
                }
                updatedCustomShortcutDirs = tools3000::search::normalizeCustomShortcutDirs(expandedJson);
                hasCustomShortcutDirsUpdate = true;
            }
            bool hasEverythingIpcUpdate = false;
            if (params.contains("externalApiEnabled") && params["externalApiEnabled"].is_boolean()) {
                const bool extEnabled = params["externalApiEnabled"].get<bool>();
                searchPatch["externalApiEnabled"] = extEnabled;
                if (extEnabled) {
                    tools3000::core::StatsManager::instance().recordFeatureUsage("use_cli_mcp");
                }
            }
            if (params.contains("everythingIpcCompat") && params["everythingIpcCompat"].is_boolean()) {
                searchPatch["everythingIpcCompat"] = params["everythingIpcCompat"].get<bool>();
                hasEverythingIpcUpdate = true;
            }
            if (params.contains("externalApiExcludePaths") && params["externalApiExcludePaths"].is_string()) {
                searchPatch["externalApiExcludePaths"] = params["externalApiExcludePaths"].get<std::string>();
            }
            if (params.contains("externalApiAllowedRoots") && params["externalApiAllowedRoots"].is_string()) {
                searchPatch["externalApiAllowedRoots"] = params["externalApiAllowedRoots"].get<std::string>();
            }
            if (params.contains("contentExtensions")) {
                const auto clean = normalizeFormatListJson(params["contentExtensions"]);
                searchPatch["contentExtensions"] = clean;
                searchPatch["customContentFormats"] = clean;
                uiPrefPatch["customContentFormats"] = clean;
            }
            if (params.contains("customContentFormats")) {
                const auto clean = normalizeFormatListJson(params["customContentFormats"]);
                searchPatch["customContentFormats"] = clean;
                searchPatch["contentExtensions"] = clean;
                uiPrefPatch["customContentFormats"] = clean;
            }
            if (params.contains("disabledContentFormats")) {
                const auto clean = normalizeFormatListJson(params["disabledContentFormats"]);
                searchPatch["disabledContentFormats"] = clean;
                uiPrefPatch["disabledContentFormats"] = clean;
            }
            if (params.contains("uiPreferences") && params["uiPreferences"].is_object()) {
                const auto& incomingUi = params["uiPreferences"];
                for (const auto& [k, v] : incomingUi.items()) {
                    if (!uiPrefPatch.contains(k)) {
                        uiPrefPatch[k] = v;
                    }
                }
                if (!params.contains("defaultSearchMode") &&
                    incomingUi.contains("searchMode") && incomingUi["searchMode"].is_string()) {
                    const std::string m = incomingUi["searchMode"].get<std::string>();
                    if (m == "name" || m == "both" || m == "content") {
                        searchPatch["defaultSearchMode"] = m;
                        searchPatch["explicitContentOnlyV1Migrated"] = true;
                        uiPrefPatch["searchMode"] = m;
                    }
                }
                if (!params.contains("defaultCategory") &&
                    incomingUi.contains("defaultCategory") && incomingUi["defaultCategory"].is_string()) {
                    const std::string cat = tools3000::search::normalizeDefaultSearchCategory(
                        incomingUi["defaultCategory"].get<std::string>());
                    searchPatch["defaultCategory"] = cat;
                    uiPrefPatch["defaultCategory"] = cat;
                    hasDefaultCategoryUpdate = true;
                }
                if (!params.contains("defaultPinnedSearchId") &&
                    incomingUi.contains("defaultPinnedSearchId") &&
                    incomingUi["defaultPinnedSearchId"].is_string()) {
                    updatedDefaultPinnedSearchId = tools3000::search::normalizeDefaultPinnedSearchId(
                        incomingUi["defaultPinnedSearchId"].get<std::string>());
                    searchPatch["defaultPinnedSearchId"] = updatedDefaultPinnedSearchId;
                    uiPrefPatch["defaultPinnedSearchId"] = updatedDefaultPinnedSearchId;
                    hasDefaultPinnedSearchIdUpdate = true;
                }
                if (!params.contains("maxResults") &&
                    incomingUi.contains("maxResultLimit") && incomingUi["maxResultLimit"].is_number()) {
                    const int mr = incomingUi["maxResultLimit"].get<int>();
                    searchPatch["maxResults"] = mr;
                    uiPrefPatch["maxResultLimit"] = mr;
                }
                if (!params.contains("excludeHidden") &&
                    incomingUi.contains("excludeHidden") && incomingUi["excludeHidden"].is_boolean()) {
                    const bool exHidden = incomingUi["excludeHidden"].get<bool>();
                    searchPatch["excludeHidden"] = exHidden;
                    uiPrefPatch["excludeHidden"] = exHidden;
                }
                if (!params.contains("excludeSystemMetadata") &&
                    incomingUi.contains("excludeSystemMetadata") && incomingUi["excludeSystemMetadata"].is_boolean()) {
                    const bool exSysMeta = incomingUi["excludeSystemMetadata"].get<bool>();
                    searchPatch["excludeSystemMetadata"] = exSysMeta;
                    uiPrefPatch["excludeSystemMetadata"] = exSysMeta;
                }
                if (incomingUi.contains("hiddenCategories") && incomingUi["hiddenCategories"].is_array()) {
                    uiPrefPatch["hiddenCategories"] = normalizeHiddenCategoriesJson(incomingUi["hiddenCategories"]);
                }
                if (incomingUi.contains("stylePresetChosen") && incomingUi["stylePresetChosen"].is_boolean()) {
                    uiPrefPatch["stylePresetChosen"] = incomingUi["stylePresetChosen"].get<bool>();
                }
                if (incomingUi.contains("emptyQueryMode") && incomingUi["emptyQueryMode"].is_string()) {
                    const std::string normMode = normalizeEmptyQueryModeStr(incomingUi["emptyQueryMode"].get<std::string>());
                    if (!normMode.empty()) {
                        uiPrefPatch["emptyQueryMode"] = normMode;
                        if (!incomingUi.contains("emptyQueryShowAll")) {
                            uiPrefPatch["emptyQueryShowAll"] = (normMode == "all_files");
                        }
                    }
                } else if (incomingUi.contains("emptyQueryShowAll") && incomingUi["emptyQueryShowAll"].is_boolean()) {
                    const bool showAll = incomingUi["emptyQueryShowAll"].get<bool>();
                    uiPrefPatch["emptyQueryShowAll"] = showAll;
                    uiPrefPatch["emptyQueryMode"] = showAll ? "all_files" : "quick_launch";
                }
                if (!params.contains("excludeGitAndModules") &&
                    incomingUi.contains("excludeGitAndModules") && incomingUi["excludeGitAndModules"].is_boolean()) {
                    const bool exGit = incomingUi["excludeGitAndModules"].get<bool>();
                    searchPatch["excludeGitAndModules"] = exGit;
                    uiPrefPatch["excludeGitAndModules"] = exGit;
                }
                if (!params.contains("pinnedSearches") &&
                    incomingUi.contains("pinnedSearches") && incomingUi["pinnedSearches"].is_array()) {
                    updatedPinnedSearches =
                        tools3000::search::sanitizePinnedSearchesJson(incomingUi["pinnedSearches"], 48u);
                    uiPrefPatch["pinnedSearches"] = updatedPinnedSearches;
                    hasPinnedSearchesUpdate = true;
                }
                if (!params.contains("pinnedItems") &&
                    incomingUi.contains("pinnedItems") && incomingUi["pinnedItems"].is_array()) {
                    const auto cleanItems = tools3000::search::sanitizePinnedItemsJson(incomingUi["pinnedItems"]);
                    searchPatch["pinnedItems"] = cleanItems;
                    uiPrefPatch["pinnedItems"] = cleanItems;
                }
                if (!params.contains("pinnedCategories") &&
                    incomingUi.contains("pinnedCategories") && incomingUi["pinnedCategories"].is_array()) {
                    const auto cleanCats = tools3000::search::sanitizePinnedCategoriesJson(incomingUi["pinnedCategories"]);
                    searchPatch["pinnedCategories"] = cleanCats;
                    uiPrefPatch["pinnedCategories"] = cleanCats;
                }
                if (!params.contains("pinnedSortMode") &&
                    incomingUi.contains("pinnedSortMode") && incomingUi["pinnedSortMode"].is_string()) {
                    const auto cleanSort = tools3000::search::normalizePinnedSortMode(incomingUi["pinnedSortMode"].get<std::string>());
                    searchPatch["pinnedSortMode"] = cleanSort;
                    uiPrefPatch["pinnedSortMode"] = cleanSort;
                }
                if (!params.contains("homeSectionOrder") &&
                    incomingUi.contains("homeSectionOrder") && incomingUi["homeSectionOrder"].is_array()) {
                    const auto cleanOrder = tools3000::search::normalizeHomeSectionOrder(incomingUi["homeSectionOrder"]);
                    searchPatch["homeSectionOrder"] = cleanOrder;
                    uiPrefPatch["homeSectionOrder"] = cleanOrder;
                }
                if (!params.contains("customExcludedPaths") && incomingUi.contains("customExcludedPaths")) {
                    const auto cleanPaths = normalizeExcludedPathListJson(incomingUi["customExcludedPaths"]);
                    searchPatch["customExcludedPaths"] = cleanPaths;
                    uiPrefPatch["customExcludedPaths"] = cleanPaths;
                }
                if (!params.contains("customExcludedFilePatterns") && incomingUi.contains("customExcludedFilePatterns")) {
                    const auto cleanFilePats = normalizeExcludedFilePatternListJson(incomingUi["customExcludedFilePatterns"]);
                    searchPatch["customExcludedFilePatterns"] = cleanFilePats;
                    uiPrefPatch["customExcludedFilePatterns"] = cleanFilePats;
                }
                if (!params.contains("customContentFormats") && !params.contains("contentExtensions") &&
                    incomingUi.contains("customContentFormats")) {
                    const auto clean = normalizeFormatListJson(incomingUi["customContentFormats"]);
                    searchPatch["customContentFormats"] = clean;
                    searchPatch["contentExtensions"] = clean;
                    uiPrefPatch["customContentFormats"] = clean;
                }
                if (!params.contains("disabledContentFormats") && incomingUi.contains("disabledContentFormats")) {
                    const auto clean = normalizeFormatListJson(incomingUi["disabledContentFormats"]);
                    searchPatch["disabledContentFormats"] = clean;
                    uiPrefPatch["disabledContentFormats"] = clean;
                }
            }
            // 单传 defaultCategory（未显式传 defaultPinnedSearchId）时自动清空 defaultPinnedSearchId，
            // 确保设置页下拉/旧 API 与默认范围卡片双向同步零冲突。
            if (hasDefaultCategoryUpdate && !hasDefaultPinnedSearchIdUpdate) {
                updatedDefaultPinnedSearchId.clear();
                searchPatch["defaultPinnedSearchId"] = "";
                uiPrefPatch["defaultPinnedSearchId"] = "";
                hasDefaultPinnedSearchIdUpdate = true;
            }
            // 更新 pinnedSearches 列表时，若当前默认常用搜索已被删除，自动清空悬空 ID 以便优雅回退 defaultCategory。
            if (hasPinnedSearchesUpdate) {
                std::string effectivePinnedId = updatedDefaultPinnedSearchId;
                if (!hasDefaultPinnedSearchIdUpdate) {
                    if (cfg.has("/search/defaultPinnedSearchId")) {
                        effectivePinnedId = cfg.get<std::string>("/search/defaultPinnedSearchId", "");
                    } else {
                        const auto curUi = cfg.get<nlohmann::json>("/search/uiPreferences", nlohmann::json::object());
                        if (curUi.is_object() && curUi.contains("defaultPinnedSearchId") &&
                            curUi["defaultPinnedSearchId"].is_string()) {
                            effectivePinnedId = curUi["defaultPinnedSearchId"].get<std::string>();
                        }
                    }
                }
                const std::string resolvedPinnedId =
                    tools3000::search::resolveEffectiveDefaultPinnedSearchId(effectivePinnedId, updatedPinnedSearches);
                if (resolvedPinnedId != effectivePinnedId) {
                    searchPatch["defaultPinnedSearchId"] = resolvedPinnedId;
                    uiPrefPatch["defaultPinnedSearchId"] = resolvedPinnedId;
                }
            }
            if (!uiPrefPatch.empty()) {
                searchPatch["uiPreferences"] = std::move(uiPrefPatch);
            }
            if (!searchPatch.empty()) {
                patch["search"] = std::move(searchPatch);
            }
            if (!patch.empty() && !cfg.mergePatch(patch, "/search")) {
                hotkeyTx.rollback();
                return {{"success", false}, {"error", "failed to persist search settings"}};
            }

            if (hasContextMenuFolderSearchUpdate) {
                if (!tools3000::core::ShellIntegrationManager::setActionEnabled(
                        tools3000::core::ShellContextAction::SearchFolder,
                        updatedContextMenuFolderSearch)) {
                    (void)cfg.set<bool>("/search/contextMenuFolderSearch", prevContextMenuFolderSearch);
                    LOG_WARN("SearchPlugin: failed to update Explorer folder search context menu, enabled={}",
                             updatedContextMenuFolderSearch);
                    return {{"success", false}, {"error", "failed to update Explorer context menu"}};
                }
            }

            if (hasPortableDirsUpdate) {
                tools3000::search::InstalledAppIndex::instance().setPortableAppDirs(std::move(updatedPortableDirs));
            }
            if (hasCustomShortcutDirsUpdate) {
                tools3000::search::InstalledAppIndex::instance().setCustomShortcutDirs(updatedCustomShortcutDirs);
            }
            if (hasMemoryPolicyUpdate) {
                // autoStart=false: 仅热推送到当前已在线的服务，严禁唤醒未运行服务
                (void)pushMemoryPolicyToRunningService(true);
            }
            if (hasKeepWindowResidentUpdate) {
                tools3000::core::EventBus::instance().publish(tools3000::core::ConfigChangedEvent{
                    "/search/keepWindowResident",
                    "",
                    updatedKeepWindowResident ? "true" : "false"
                });
            }
            if (hasExplorerTypeToSearchUpdate) {
                tools3000::core::EventBus::instance().publish(tools3000::core::ConfigChangedEvent{
                    "/search/explorerTypeToSearch",
                    "",
                    updatedExplorerTypeToSearch ? "true" : "false"
                });
            }
            if (hasAutoBypassFullscreenUpdate) {
                tools3000::core::EventBus::instance().publish(tools3000::core::ConfigChangedEvent{
                    "/search/autoBypassFullscreen",
                    "",
                    updatedAutoBypassFullscreen ? "true" : "false"
                });
            }

            const auto folderBridgeCb = makeFolderIndexBridgeCallbacks();
            if (hasIndexExcludeDrivesUpdate) {
                (void)tools3000::search::pushIndexExcludeDrivesToRunningService(/*onlyIfConfigured=*/false, folderBridgeCb);
            }
            if (hasIndexedFoldersUpdate) {
                tools3000::search::applyIndexedFoldersConfigUpdate(updatedIndexedFolders, folderBridgeCb);
            }
            if (hasEnabledDrivesUpdate) {
                tools3000::search::syncEnabledDrivesToRunningService(updatedEnabledDrives, folderBridgeCb);
            }

            if (hasEverythingIpcUpdate) {
                syncEverythingIpcBridgeFromConfig();
            }
            if (hotkeyTx.hasPreviewShortcutUpdate) {
                syncSearchPreviewShortcutToHook(hotkeyTx.updatedPreviewShortcut);
            }
            if (!patch.empty()) {
                nlohmann::json eventPayload = nlohmann::json::object();
                if (patch.contains("search") && patch["search"].is_object()) {
                    eventPayload = patch["search"];
                }
                if (patch.contains("hotkeys") && patch["hotkeys"].is_object()) {
                    if (patch["hotkeys"].contains("Toggle Search")) {
                        eventPayload["hotkey"] = patch["hotkeys"]["Toggle Search"];
                    }
                    if (patch["hotkeys"].contains("Search In Current Folder")) {
                        eventPayload["folderHotkey"] = patch["hotkeys"]["Search In Current Folder"];
                    }
                }
                if (hotkeyTx.hasPreviewShortcutUpdate) {
                    eventPayload["previewShortcut"] = hotkeyTx.updatedPreviewShortcut;
                }
                tools3000::core::MessageBridge::instance().pushEvent(
                    "search:settingsChanged", std::move(eventPayload));
            }
            if (hotkeyTx.anyHotkeyChanged()) {
                tools3000::core::MessageBridge::instance().pushEvent(
                    "hotkeys:changed", {{"source", "search"}});
            }

            return {{"success", true}};
        };
        mb.registerHandler("search.saveSettings", saveSearchSettingsHandler);
        mb.registerHandler("search.updateSettings", saveSearchSettingsHandler);

        mb.registerHandler("search.batchGetIcons", [](const nlohmann::json& params) -> nlohmann::json {
            nlohmann::json result = nlohmann::json::object();
            bool truncated = false;
            constexpr size_t kMaxBatchIconItems = 48u;
            constexpr auto kBatchTimeBudget = std::chrono::milliseconds(1500);
            const auto batchStartedAt = std::chrono::steady_clock::now();
            size_t processedCount = 0;

            std::vector<std::string> pendingKeys;
            std::vector<tools3000::core::WinUtils::FileTypeIconQuery> pendingQueries;

            if (params.contains("items") && params["items"].is_array()) {
                for (const auto& item : params["items"]) {
                    if (processedCount >= kMaxBatchIconItems ||
                        (std::chrono::steady_clock::now() - batchStartedAt) >= kBatchTimeBudget) {
                        truncated = true;
                        break;
                    }
                    const std::string extIn = item.value("ext", "");
                    const bool isDir = item.value("isDirectory", false);
                    const std::string path = item.value("path", "");
                    const std::string resultType = item.value("resultType", "");
                    const std::string browserSource = item.value("browserSource", "");
                    std::string key = item.value("key", "");
                    if (key.empty()) {
                        key = isDir ? "::dir::" : (!path.empty() ? ("path:" + tools3000::core::WinUtils::toLower(path)) : extIn);
                    }
                    if (result.contains(key)) {
                        continue;
                    }
                    ++processedCount;

                    const bool isBookmark = (resultType == "bookmark") ||
                        tools3000::search::BrowserBookmarkIndex::isSafeHttpUrl(path);
                    if (isBookmark) {
                        result[key] = tools3000::search::BrowserBookmarkIndex::instance().getBookmarkIconBase64(
                            path, browserSource);
                        continue;
                    }

                    const bool isCommand = (resultType == "command") ||
                        (path.size() >= 6 && _strnicmp(path.c_str(), "cmd://", 6) == 0);
                    if (isCommand) {
                        const std::string cmdId = tools3000::search::SystemCommandCatalog::extractCommandIdFromUri(path);
                        const std::wstring nativePath = !cmdId.empty()
                            ? tools3000::search::SystemCommandCatalog::resolveNativeIconPath(cmdId)
                            : std::wstring{};
                        if (nativePath.empty()) {
                            result[key] = "";
                        } else {
                            result[key] = "";
                            pendingKeys.push_back(key);
                            pendingQueries.push_back({L"", false, nativePath});
                        }
                        continue;
                    }

                    std::string ext = extIn;
                    if (ext.empty() && !isDir && path.size() >= 6 &&
                        _strnicmp(path.c_str(), "shell:", 6) == 0) {
                        ext = ".exe";
                    }
                    result[key] = "";
                    pendingKeys.push_back(key);
                    pendingQueries.push_back({
                        tools3000::core::WinUtils::utf8ToWstring(ext),
                        isDir,
                        tools3000::core::WinUtils::utf8ToWstring(path),
                    });
                }
            }

            if (!pendingQueries.empty()) {
                const auto resolved = tools3000::core::WinUtils::batchGetFileTypeIconsBase64(pendingQueries);
                const size_t count = (std::min)(pendingKeys.size(), resolved.size());
                for (size_t i = 0; i < count; ++i) {
                    result[pendingKeys[i]] = resolved[i];
                }
            }
            return {{"success", true}, {"icons", result}, {"truncated", truncated}};
        });

        mb.registerHandler("search.batchGetProperties", [](const nlohmann::json& params) -> nlohmann::json {
            return SearchPropertyExtractor::instance().handleBatchRequestJson(params);
        });

        mb.registerHandler("search.recordRun", [](const nlohmann::json& params) -> nlohmann::json {
            std::string path = expandClientUserEnvUtf8(
                params.value("path", ""),
                tools3000::service::search_limits::MaxPathUtf8Bytes);
            if (path.empty()) return {{"success", false}};
            // 统一主进程 Frecency 计数持久化（支持 cmd://、应用、书签与本地文件，完全离线零唤醒）
            tools3000::search::LauncherFrecencyStore::instance().recordRun(path);
            if (isNonFileLauncherUri(path)) {
                return {{"success", true}};
            }
            nlohmann::json req;
            req["action"] = "recordRun";
            req["path"] = path;
            DWORD err = 0;
            (void)querySearchService(req.dump(), err, /*autoStart=*/false, 2500);
            return {{"success", true}};
        });

        mb.registerHandler("search.recordSearch", [](const nlohmann::json& params) -> nlohmann::json {
            const auto parsed = tools3000::service::search_history_protocol::extractRecordSearchTerm(params);
            if (!parsed.ok()) return {{"success", false}};
            const auto req = tools3000::service::search_history_protocol::buildServiceRecordSearchRequest(parsed.term);
            DWORD err = 0;
            auto res = querySearchService(req.dump(), err, /*autoStart=*/false, 2500);
            if (res && !res->empty()) {
                try {
                    auto parsedRes = nlohmann::json::parse(*res);
                    if (parsedRes.is_object() && parsedRes.contains("success")) {
                        return parsedRes;
                    }
                } catch (...) {
                }
            }
            return {{"success", res.has_value()}};
        });

        mb.registerHandler("search.getSearchHistory", [](const nlohmann::json& params) -> nlohmann::json {
            nlohmann::json req;
            req["action"] = "getSearchHistory";
            if (params.contains("limit")) req["limit"] = params["limit"];
            DWORD err = 0;
            auto res = querySearchService(req.dump(), err, /*autoStart=*/false, 3500);
            if (res && !res->empty()) {
                try {
                    return nlohmann::json::parse(*res);
                } catch (const nlohmann::json::exception& error) {
                    LOG_WARN("search.getSearchHistory 返回了无效 JSON: {}", error.what());
                }
            }
            return {{"success", false}, {"history", nlohmann::json::array()}};
        });

        mb.registerHandler("search.removeSearchHistory", [](const nlohmann::json& params) -> nlohmann::json {
            const auto parsed = tools3000::service::search_history_protocol::extractRemoveSearchTerm(params);
            if (!parsed.ok()) return {{"success", false}};
            const auto req = tools3000::service::search_history_protocol::buildServiceRemoveSearchRequest(parsed.term);
            DWORD err = 0;
            auto res = querySearchService(req.dump(), err, /*autoStart=*/true, 3500);
            if (res && !res->empty()) {
                try {
                    auto parsedRes = nlohmann::json::parse(*res);
                    if (parsedRes.is_object() && parsedRes.contains("success")) {
                        return parsedRes;
                    }
                } catch (...) {
                }
            }
            return {{"success", res.has_value()}};
        });

        mb.registerHandler("search.clearSearchHistory", [](const nlohmann::json&) -> nlohmann::json {
            nlohmann::json req;
            req["action"] = "clearSearchHistory";
            DWORD err = 0;
            auto res = querySearchService(req.dump(), err, /*autoStart=*/true, 3500);
            return {{"success", res.has_value()}};
        });

        mb.registerHandler("search.getDbStats", [](const nlohmann::json&) -> nlohmann::json {
            nlohmann::json req;
            req["action"] = "getDbStats";
            DWORD err = 0;
            auto res = querySearchService(req.dump(), err, /*autoStart=*/false, 3500);
            if (res && !res->empty()) {
                try {
                    auto parsed = nlohmann::json::parse(*res);
                    if (parsed.is_object() && parsed.contains("totalRecords") && parsed["totalRecords"].is_number_unsigned()) {
                        const uint64_t totalRecords = parsed["totalRecords"].get<uint64_t>();
                        if (totalRecords > 0) {
                            auto& cfg = tools3000::core::ConfigManager::instance();
                            const uint64_t prev = cfg.get<uint64_t>("/search/lastKnownTotalRecords", 0);
                            if (prev == 0 || searchDbScaleTier(prev) != searchDbScaleTier(totalRecords)) {
                                cfg.set<uint64_t>("/search/lastKnownTotalRecords", totalRecords);
                            }
                        }
                    }
                    return parsed;
                } catch (const nlohmann::json::exception& error) {
                    LOG_WARN("search.getDbStats 返回了无效 JSON: {}", error.what());
                }
            }
            return {{"success", false}};
        });

        // 这些处理器要跨进程等待搜索服务或执行潜在阻塞的磁盘/Shell 图标提取。放在
        // WebView2 的 UI 线程上同步执行会让搜索窗口在整个等待期间无法响应键盘
        // 输入。打开文件、定位文件夹、属性窗口和右键菜单等 Shell 操作有前台窗口/
        // COM 线程亲和性，必须留在调用窗口的同步路径上；其内部需要时会自行异步。
        for (const char* method : {
                 "search.query",
                 "search.openViewport",
                 "search.fetchViewportPage",
                 "search.queryLocalInstant",
                 "search.getIndexGeneration",
                 "search.getSettings",
                 "search.updateSettings",
                 "search.setIndexExcludeDrives",
                 "search.getIndexedFoldersStatus",
                 "search.syncIndexedFolder",
                 "search.sync",
                 "search.rebuildIndex",
                 "search.getServiceStatus",
                 "search.installSystemService",
                 "search.trimMemory",
                 "search.stopService",
                 "search.getSearchHistory",
                 "search.removeSearchHistory",
                 "search.clearSearchHistory",
                 "search.recordRun",
                 "search.recordSearch",
                 "search.getDrives",
                 "search.batchGetIcons",
                 "search.batchGetProperties",
                 "search.getDbStats",
                 "search.warmup",
                 "search.renamePath",
             }) {
            mb.markMethodAsync(method);
        }

        return true;
    }

    void shutdown() override {
        LOG_INFO("SearchPlugin: 关闭");
        tools3000::search::UserFolderIndexWorker::instance().shutdown();
        g_warmupWorker.join();
        g_warmupInFlight.store(false, std::memory_order_release);
        // 主程序退出前：
        // - 当用户显式开启 /search/stopServiceOnExit 时，仅在服务已在线的情况下优雅发送停服并落盘快照
        //   （若服务原本未启动，绝对 0 唤醒、0 触碰）；
        // - 默认关闭（false）时严格维持既有 DEMAND_START 会话常驻契约，绝不发送 shutdown，
        //   仅在非 full_resident 且管道在线时发一次非阻塞轻度修剪。
        const auto exitPolicy = readMemoryPolicyFromConfig();
        if (exitPolicy.stopServiceOnExit) {
            (void)stopRunningSearchServiceGracefullyForExit(/*pipeTimeoutMs=*/2500, /*waitClosedMs=*/1200);
        } else if (exitPolicy.memoryMode != "full_resident" &&
                   !g_searchPipe.empty() &&
                   isAnySearchPipeReady(1)) {
            DWORD trimErr = ERROR_SUCCESS;
            // 显式标记 manual=false：遵循机械盘零 pagefile 换页保护策略，防止退出主程序时把旧堆强刷进机械盘 pagefile.sys (#29)
            (void)querySearchService(R"({"action":"trimMemory","manual":false})", trimErr, /*autoStart=*/false, 800);
        }
        g_searchPluginShuttingDown.store(true, std::memory_order_release);
        tools3000::search::EverythingIpcBridge::instance().stop();
        g_memoryPolicySynced.store(false, std::memory_order_release);
        closeAllPooledPipes();
        tools3000::search::BrowserBookmarkIndex::instance().clearCache();
        tools3000::search::InstalledAppIndex::instance().shutdown();
        tools3000::search::LauncherFrecencyStore::instance().flush();
        tools3000::core::MessageBridge::instance().unregisterHandlersByPrefix("search.");
        // 索引服务一旦因显式搜索需求启动，即独立常驻。
        // 主程序退出不发送 shutdown；SCM 的 demand start 保证下次开机不自启。
    }
};

} // namespace tools3000::search

extern "C" __declspec(dllexport) tools3000::core::IPlugin* CreatePlugin() {
    static tools3000::search::SearchPlugin instance;
    return &instance;
}

extern "C" __declspec(dllexport) std::uint32_t GetPluginAbiVersion() {
    return tools3000::core::CurrentPluginAbiVersion;
}

extern "C" __declspec(dllexport) std::size_t Tools3000Search_ResolveEffectiveExcludesForTest(
    const char* paramsJson, const char* queryUtf8, char* outBuf, std::size_t outBufSize) {
    nlohmann::json params = nlohmann::json::object();
    if (paramsJson != nullptr && paramsJson[0] != '\0') {
        try { params = nlohmann::json::parse(paramsJson); } catch (...) {}
    }
    const std::string query = (queryUtf8 != nullptr) ? std::string(queryUtf8) : std::string{};
    const std::string dumped = nlohmann::json(buildEffectiveSearchExcludes(params, query)).dump();
    if (outBuf != nullptr && outBufSize > 0) {
        const std::size_t n = (std::min)(dumped.size(), outBufSize - 1);
        std::memcpy(outBuf, dumped.data(), n);
        outBuf[n] = '\0';
    }
    return dumped.size();
}
