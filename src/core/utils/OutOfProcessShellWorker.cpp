// ─────────────────────────────────────────────────────────────────────────────
// OutOfProcessShellWorker.cpp — 短命子进程隔离的高危 Shell / COM 操作工作器实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/OutOfProcessShellWorker.h"
#include "common/AtomicFile.h"
#include "core/config/ConfigManager.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/logger/Logger.h"
#include "core/utils/DesignAndCadPreview.h"
#include "core/utils/ShellContextMenuService.h"
#include "core/utils/WinUtils.h"
#include "core/utils/WinUtilsShellWorkers.h"

#include <nlohmann/json.hpp>
#include <ole2.h>
#include <shellapi.h>

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cwchar>
#include <cwctype>
#include <fstream>
#include <mutex>
#include <sstream>
#include <system_error>

namespace tools3000::core {

namespace {

constexpr uint32_t kDefaultExecuteTimeoutMs = 4500u;
constexpr uint32_t kUiThreadExecuteTimeoutCapMs = 1200u;
constexpr uint32_t kMinThumbnailTimeoutMs = 200u;
constexpr uint32_t kMaxThumbnailTimeoutMs = 15000u;
constexpr uint32_t kMinThumbnailSizePx = 128u;
constexpr uint32_t kMaxThumbnailSizePx = 2560u;
constexpr DWORD kThumbnailTerminateWaitMs = 500u;
constexpr DWORD kMenuWorkerCancelWaitMs = 150u;
constexpr DWORD kMenuWorkerTerminateWaitMs = 300u;
constexpr ULONGLONG kPropertiesMaxLifetimeMs = 30ULL * 60ULL * 1000ULL;
constexpr ULONGLONG kPropertiesInitialAppearGraceMs = 5000ULL;
constexpr ULONGLONG kPropertiesCloseDebounceMs = 400ULL;
constexpr DWORD kPropertiesPumpSliceMs = 150u;
constexpr size_t kMaxPathFieldChars = 32768u;
constexpr size_t kMaxVerbFieldChars = 64u;
constexpr wchar_t kShellMenuHostClassName[] = L"Tools3000_ShellMenuHost";

std::atomic<uint64_t> g_shellWorkerJobSeq{1};
std::atomic<bool> g_insideShellWorkerProcess{false};
std::atomic<bool> g_allowWorkerInTestModeOverride{false};

std::mutex g_activeMenuWorkerMutex;
DWORD g_activeMenuWorkerPid = 0;
HANDLE g_activeMenuWorkerProcess = nullptr;

struct ScopedInsideShellWorkerGuard final {
    ScopedInsideShellWorkerGuard() noexcept {
        g_insideShellWorkerProcess.store(true, std::memory_order_release);
    }
    ~ScopedInsideShellWorkerGuard() noexcept {
        g_insideShellWorkerProcess.store(false, std::memory_order_release);
    }
    ScopedInsideShellWorkerGuard(const ScopedInsideShellWorkerGuard&) = delete;
    ScopedInsideShellWorkerGuard& operator=(const ScopedInsideShellWorkerGuard&) = delete;
};

struct ScopedOleGuard final {
    bool active = false;
    ScopedOleGuard() noexcept {
        const HRESULT hr = OleInitialize(nullptr);
        active = (hr == S_OK || hr == S_FALSE);
    }
    ~ScopedOleGuard() noexcept {
        if (active) {
            OleUninitialize();
        }
    }
    ScopedOleGuard(const ScopedOleGuard&) = delete;
    ScopedOleGuard& operator=(const ScopedOleGuard&) = delete;
};

bool equalsAsciiIgnoreCaseW(std::wstring_view a, std::wstring_view b) noexcept {
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); ++i) {
        const wchar_t ca = (a[i] >= L'A' && a[i] <= L'Z') ? static_cast<wchar_t>(a[i] + 32) : a[i];
        const wchar_t cb = (b[i] >= L'A' && b[i] <= L'Z') ? static_cast<wchar_t>(b[i] + 32) : b[i];
        if (ca != cb) return false;
    }
    return true;
}

bool containsControlCharsW(std::wstring_view text) noexcept {
    for (wchar_t ch : text) {
        if (ch < 0x20) return true;
    }
    return false;
}

bool containsEmbeddedNulW(std::wstring_view text) noexcept {
    for (wchar_t ch : text) {
        if (ch == L'\0') return true;
    }
    return false;
}

bool isEnvFlagEnabled(const wchar_t* name) noexcept {
    wchar_t buf[32]{};
    const DWORD len = GetEnvironmentVariableW(name, buf, static_cast<DWORD>(std::size(buf)));
    if (len == 0 || len >= std::size(buf)) return false;
    return _wcsicmp(buf, L"1") == 0 || _wcsicmp(buf, L"true") == 0;
}

bool isCommandLineInsideShellWorker() noexcept {
    const wchar_t* cmd = GetCommandLineW();
    if (!cmd) return false;
    const std::wstring lower = WinUtils::toLower(std::wstring(cmd));
    return lower.find(L"--worker=shell-action") != std::wstring::npos ||
           lower.find(L"--worker=shell-menu") != std::wstring::npos;
}

std::wstring resolveWorkerExecutablePath() {
    std::wstring buf(MAX_PATH, L'\0');
    for (;;) {
        const DWORD len = GetModuleFileNameW(nullptr, buf.data(), static_cast<DWORD>(buf.size()));
        if (len == 0) return {};
        if (len < buf.size() - 1) {
            buf.resize(len);
            break;
        }
        if (buf.size() >= kMaxPathFieldChars) return {};
        buf.resize(buf.size() * 2);
    }

    const std::filesystem::path selfPath(buf);
    const std::wstring filenameLower = WinUtils::toLower(selfPath.filename().wstring());
    if (filenameLower == L"tools3000.exe") {
        return buf;
    }

    std::error_code ec;
    const std::filesystem::path siblingHost = selfPath.parent_path() / L"Tools3000.exe";
    if (std::filesystem::is_regular_file(siblingHost, ec) && !ec) {
        return siblingHost.wstring();
    }
    return {};
}

std::filesystem::path ensureWorkerTempDirectory() {
    std::error_code ec;
    const std::filesystem::path tempDir = WinUtils::getAppDataDirectory() / L"temp";
    std::filesystem::create_directories(tempDir, ec);
    return tempDir;
}

std::wstring nextJobStem(const wchar_t* prefix) {
    const uint64_t seq = g_shellWorkerJobSeq.fetch_add(1, std::memory_order_relaxed);
    return std::wstring(prefix) + L"_" + std::to_wstring(GetCurrentProcessId()) + L"_" +
           std::to_wstring(GetTickCount64()) + L"_" + std::to_wstring(seq);
}

HANDLE createKillOnCloseJobForChild(HANDLE hChildProcess) noexcept {
    HANDLE hJob = CreateJobObjectW(nullptr, nullptr);
    if (!hJob) return nullptr;
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION jeli{};
    jeli.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    if (!SetInformationJobObject(hJob, JobObjectExtendedLimitInformation, &jeli, sizeof(jeli)) ||
        !AssignProcessToJobObject(hJob, hChildProcess)) {
        CloseHandle(hJob);
        return nullptr;
    }
    return hJob;
}

bool spawnWorkerProcess(const std::wstring& exePath,
                        const std::wstring& workerFlag,
                        const std::filesystem::path& jobPath,
                        bool wantUnelevated,
                        bool createSuspended,
                        PROCESS_INFORMATION& outPi,
                        DWORD* outLastError = nullptr) {
    ZeroMemory(&outPi, sizeof(outPi));
    if (outLastError) *outLastError = ERROR_SUCCESS;

    const std::wstring cmdLine =
        L"\"" + exePath + L"\" --worker=" + workerFlag + L" \"--job=" + jobPath.wstring() + L"\"";
    const std::wstring workDir = std::filesystem::path(exePath).parent_path().wstring();
    const DWORD baseFlags =
        CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB | (createSuspended ? CREATE_SUSPENDED : 0u);

    if (wantUnelevated) {
        DWORD tokenErr = ERROR_SUCCESS;
        if (shell_launch_detail::tryCreateProcessUnelevatedViaShellToken(
                exePath,
                cmdLine,
                workDir,
                baseFlags,
                outPi,
                &tokenErr,
                /*inheritCallerEnvironment=*/true)) {
            return true;
        }
        LOG_WARN("OutOfProcessShellWorker: medium-IL shell token launch unavailable (flag={}, err={}); falling back to inherited CreateProcessW",
                 WinUtils::wstringToUtf8(workerFlag), tokenErr);
    }

    auto tryDirect = [&](DWORD flags, DWORD& errOut) -> bool {
        STARTUPINFOW si{};
        si.cb = sizeof(si);
        std::wstring mutableCmd = cmdLine;
        PROCESS_INFORMATION pi{};
        if (CreateProcessW(
                exePath.c_str(),
                mutableCmd.data(),
                nullptr,
                nullptr,
                FALSE,
                flags,
                nullptr,
                workDir.empty() ? nullptr : workDir.c_str(),
                &si,
                &pi)) {
            AllowSetForegroundWindow(pi.dwProcessId);
            outPi = pi;
            return true;
        }
        errOut = GetLastError();
        return false;
    };

    DWORD directErr = ERROR_SUCCESS;
    if (tryDirect(baseFlags, directErr)) {
        return true;
    }
    const DWORD fallbackFlags = baseFlags & ~static_cast<DWORD>(CREATE_BREAKAWAY_FROM_JOB);
    if ((baseFlags & CREATE_BREAKAWAY_FROM_JOB) != 0 && tryDirect(fallbackFlags, directErr)) {
        return true;
    }

    if (outLastError) *outLastError = directErr;
    return false;
}

bool waitForProcessHandleBounded(HANDLE hProcess, DWORD timeoutMs) noexcept {
    if (!hProcess) return true;
    const auto& dispatcher = MainThreadDispatcher::instance();
    const bool onUiThread = dispatcher.isInitialized() && dispatcher.isOwnerThread();
    if (!onUiThread) {
        return WaitForSingleObject(hProcess, timeoutMs) == WAIT_OBJECT_0;
    }

    const ULONGLONG startTick = GetTickCount64();
    for (;;) {
        const ULONGLONG elapsed = GetTickCount64() - startTick;
        if (elapsed >= static_cast<ULONGLONG>(timeoutMs)) {
            return WaitForSingleObject(hProcess, 0) == WAIT_OBJECT_0;
        }
        const DWORD remaining = static_cast<DWORD>(static_cast<ULONGLONG>(timeoutMs) - elapsed);
        const DWORD waitRes = MsgWaitForMultipleObjectsEx(
            1, &hProcess, remaining, QS_SENDMESSAGE, MWMO_INPUTAVAILABLE);
        if (waitRes == WAIT_OBJECT_0) {
            return true;
        }
        if (waitRes == WAIT_OBJECT_0 + 1) {
            MSG ignored{};
            PeekMessageW(&ignored, nullptr, 0, 0, PM_NOREMOVE);
            continue;
        }
        if (waitRes == WAIT_TIMEOUT) {
            return WaitForSingleObject(hProcess, 0) == WAIT_OBJECT_0;
        }
        return WaitForSingleObject(hProcess, 0) == WAIT_OBJECT_0;
    }
}

struct PidWindowProbe {
    DWORD pid = 0;
    bool hasMenuHost = false;
    bool hasVisibleNonMenuWindow = false;
    HWND menuHostHwnd = nullptr;
};

PidWindowProbe inspectProcessWindows(DWORD targetPid) noexcept {
    PidWindowProbe probe{};
    probe.pid = targetPid;
    if (targetPid == 0) return probe;

    EnumWindows([](HWND hwnd, LPARAM lp) -> BOOL {
        auto* p = reinterpret_cast<PidWindowProbe*>(lp);
        DWORD pid = 0;
        GetWindowThreadProcessId(hwnd, &pid);
        if (pid != p->pid) return TRUE;

        wchar_t cls[128]{};
        if (GetClassNameW(hwnd, cls, static_cast<int>(std::size(cls))) > 0 &&
            wcscmp(cls, kShellMenuHostClassName) == 0) {
            p->hasMenuHost = true;
            p->menuHostHwnd = hwnd;
            return TRUE;
        }

        if (IsWindowVisible(hwnd)) {
            RECT rc{};
            if (GetWindowRect(hwnd, &rc) && (rc.right - rc.left) > 16 && (rc.bottom - rc.top) > 16) {
                p->hasVisibleNonMenuWindow = true;
            }
        }
        return TRUE;
    }, reinterpret_cast<LPARAM>(&probe));
    return probe;
}

bool hasAnyVisibleTopLevelWindowForPid(DWORD targetPid) noexcept {
    if (targetPid == 0) return false;
    struct EnumCtx {
        DWORD pid = 0;
        bool found = false;
    } ctx{targetPid, false};

    EnumWindows([](HWND hwnd, LPARAM lp) -> BOOL {
        auto* c = reinterpret_cast<EnumCtx*>(lp);
        DWORD pid = 0;
        GetWindowThreadProcessId(hwnd, &pid);
        if (pid != c->pid) return TRUE;
        if (!IsWindowVisible(hwnd)) return TRUE;

        RECT rc{};
        if (GetWindowRect(hwnd, &rc) && (rc.right - rc.left) > 16 && (rc.bottom - rc.top) > 16) {
            c->found = true;
            return FALSE;
        }
        return TRUE;
    }, reinterpret_cast<LPARAM>(&ctx));
    return ctx.found;
}

void pumpUntilProcessTopLevelWindowsClose(ULONGLONG maxLifetimeMs,
                                          ULONGLONG initialAppearGraceMs,
                                          ULONGLONG closeDebounceMs) noexcept {
    if (WinUtils::isAutomatedTestEnvironment()) {
        return;
    }
    const DWORD selfPid = GetCurrentProcessId();
    const ULONGLONG startTick = GetTickCount64();
    bool everSawWindow = false;
    ULONGLONG absentSinceTick = 0;

    for (;;) {
        MSG msg{};
        while (PeekMessageW(&msg, nullptr, 0, 0, PM_REMOVE)) {
            if (msg.message == WM_QUIT) {
                return;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        const ULONGLONG now = GetTickCount64();
        const ULONGLONG elapsed = now - startTick;
        if (elapsed >= maxLifetimeMs) {
            break;
        }

        if (hasAnyVisibleTopLevelWindowForPid(selfPid)) {
            everSawWindow = true;
            absentSinceTick = 0;
        } else {
            if (!everSawWindow) {
                if (elapsed >= initialAppearGraceMs) {
                    break;
                }
            } else {
                if (absentSinceTick == 0) {
                    absentSinceTick = now;
                } else if ((now - absentSinceTick) >= closeDebounceMs) {
                    break;
                }
            }
        }

        (void)MsgWaitForMultipleObjectsEx(
            0, nullptr, kPropertiesPumpSliceMs, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
    }
}

void cancelTrackedMenuWorker(bool forceTerminateAll) noexcept {
    DWORD oldPid = 0;
    HANDLE oldHandle = nullptr;
    {
        std::lock_guard<std::mutex> lock(g_activeMenuWorkerMutex);
        oldPid = g_activeMenuWorkerPid;
        oldHandle = g_activeMenuWorkerProcess;
        g_activeMenuWorkerPid = 0;
        g_activeMenuWorkerProcess = nullptr;
    }

    if (!oldHandle) return;
    if (WaitForSingleObject(oldHandle, 0) == WAIT_TIMEOUT) {
        const PidWindowProbe probe = inspectProcessWindows(oldPid);
        if (probe.hasMenuHost && probe.menuHostHwnd && IsWindow(probe.menuHostHwnd)) {
            PostMessageW(probe.menuHostHwnd, WM_CANCELMODE, 0, 0);
        }

        // 若旧菜单 Worker 已销毁菜单宿主窗且当前正托管用户刚打开的独立「属性」弹窗，
        // 仅在宿主整体关闭时强制结束；再次右键其他文件时保留已打开的属性窗以免误杀。
        const bool hostingStandaloneDialogOnly = !probe.hasMenuHost && probe.hasVisibleNonMenuWindow;
        if (forceTerminateAll || !hostingStandaloneDialogOnly) {
            if (WaitForSingleObject(oldHandle, kMenuWorkerCancelWaitMs) == WAIT_TIMEOUT) {
                TerminateProcess(oldHandle, ERROR_CANCELLED);
                WaitForSingleObject(oldHandle, kMenuWorkerTerminateWaitMs);
            }
        }
    }
    CloseHandle(oldHandle);
}

std::string readCurrentThemeModeSafe() {
    try {
        return ConfigManager::instance().get<std::string>("/general/theme", "system");
    } catch (...) {
        return "system";
    }
}

bool readAllTextFromFile(const std::filesystem::path& filePath, std::string& outText) {
    outText.clear();
    std::ifstream ifs(filePath, std::ios::binary);
    if (!ifs) return false;
    std::ostringstream oss;
    oss << ifs.rdbuf();
    if (!ifs.good() && !ifs.eof()) return false;
    outText = oss.str();
    return !outText.empty();
}

}  // namespace

std::string serializeShellWorkerJobJson(const ShellWorkerJobPayload& job) {
    nlohmann::json doc = {
        {"version", 1},
        {"action", WinUtils::wstringToUtf8(job.action)},
        {"file", WinUtils::wstringToUtf8(job.file)},
        {"args", WinUtils::wstringToUtf8(job.args)},
        {"workingDir", WinUtils::wstringToUtf8(job.workingDir)},
        {"verb", WinUtils::wstringToUtf8(job.verb)},
        {"outputPath", WinUtils::wstringToUtf8(job.outputPath)},
        {"themeMode", job.themeMode},
        {"suppressUiErrors", job.suppressUiErrors},
        {"extendedVerbs", job.extendedVerbs},
        {"screenX", job.screenX},
        {"screenY", job.screenY},
        {"requestedSizePx", job.requestedSizePx},
        {"timeoutMs", job.timeoutMs},
        {"ownerHintHwnd", job.ownerHintHwnd},
    };
    return doc.dump(-1, ' ', false, nlohmann::json::error_handler_t::replace);
}

bool deserializeShellWorkerJobJson(std::string_view jsonText, ShellWorkerJobPayload& outJob) {
    outJob = ShellWorkerJobPayload{};
    if (jsonText.empty()) return false;
    try {
        const nlohmann::json doc = nlohmann::json::parse(jsonText.begin(), jsonText.end());
        if (!doc.is_object()) return false;
        if (!doc.contains("action") || !doc["action"].is_string()) return false;
        if (!doc.contains("file") || !doc["file"].is_string()) return false;

        outJob.action = WinUtils::utf8ToWstring(doc.value("action", std::string{}));
        outJob.file = WinUtils::utf8ToWstring(doc.value("file", std::string{}));
        outJob.args = WinUtils::utf8ToWstring(doc.value("args", std::string{}));
        outJob.workingDir = WinUtils::utf8ToWstring(doc.value("workingDir", std::string{}));
        outJob.verb = WinUtils::utf8ToWstring(doc.value("verb", std::string{}));
        outJob.outputPath = WinUtils::utf8ToWstring(doc.value("outputPath", std::string{}));
        outJob.themeMode = doc.value("themeMode", std::string{});
        outJob.suppressUiErrors = doc.value("suppressUiErrors", true);
        outJob.extendedVerbs = doc.value("extendedVerbs", false);
        outJob.screenX = doc.value("screenX", -1);
        outJob.screenY = doc.value("screenY", -1);
        outJob.requestedSizePx = doc.value("requestedSizePx", 1600u);
        outJob.timeoutMs = doc.value("timeoutMs", kDefaultExecuteTimeoutMs);
        outJob.ownerHintHwnd = doc.value("ownerHintHwnd", uint64_t{0});
        return validateShellWorkerJobPayload(outJob);
    } catch (...) {
        outJob = ShellWorkerJobPayload{};
        return false;
    }
}

bool shouldRunShellWorkerUnelevated(bool parentElevated,
                                    std::wstring_view action,
                                    std::wstring_view verb) noexcept {
    if (!parentElevated) {
        return false;
    }
    if (equalsAsciiIgnoreCaseW(verb, L"runas")) {
        return false;
    }
    if (equalsAsciiIgnoreCaseW(action, L"execute") ||
        equalsAsciiIgnoreCaseW(action, L"properties") ||
        equalsAsciiIgnoreCaseW(action, L"thumbnail") ||
        equalsAsciiIgnoreCaseW(action, L"context-menu")) {
        return true;
    }
    return false;
}

std::wstring resolveShellWorkerModeFlag(std::wstring_view action) {
    if (equalsAsciiIgnoreCaseW(action, L"context-menu")) {
        return L"shell-menu";
    }
    if (equalsAsciiIgnoreCaseW(action, L"execute") ||
        equalsAsciiIgnoreCaseW(action, L"properties") ||
        equalsAsciiIgnoreCaseW(action, L"thumbnail")) {
        return L"shell-action";
    }
    return {};
}

bool isValidShellWorkerJobFilePath(const std::filesystem::path& jobFilePath) noexcept {
    try {
        if (jobFilePath.empty()) return false;
        const std::wstring raw = jobFilePath.wstring();
        if (raw.size() > kMaxPathFieldChars || containsControlCharsW(raw)) {
            return false;
        }
        if (!jobFilePath.is_absolute()) {
            return false;
        }
        for (const auto& part : jobFilePath) {
            if (part == L"..") {
                return false;
            }
        }
        const std::wstring ext = jobFilePath.extension().wstring();
        if (!equalsAsciiIgnoreCaseW(ext, L".json")) {
            return false;
        }
        if (tools3000::common::pathContainsReparsePoint(raw)) {
            return false;
        }
        return true;
    } catch (...) {
        return false;
    }
}

bool validateShellWorkerJobPayload(const ShellWorkerJobPayload& job) noexcept {
    const bool knownAction =
        equalsAsciiIgnoreCaseW(job.action, L"execute") ||
        equalsAsciiIgnoreCaseW(job.action, L"properties") ||
        equalsAsciiIgnoreCaseW(job.action, L"thumbnail") ||
        equalsAsciiIgnoreCaseW(job.action, L"context-menu");
    if (!knownAction) return false;

    if (job.file.empty() || job.file.size() > kMaxPathFieldChars || containsControlCharsW(job.file)) {
        return false;
    }
    if (job.verb.size() > kMaxVerbFieldChars || containsControlCharsW(job.verb)) {
        return false;
    }
    if (job.args.size() > kMaxPathFieldChars || containsEmbeddedNulW(job.args)) {
        return false;
    }
    if (job.workingDir.size() > kMaxPathFieldChars || containsControlCharsW(job.workingDir)) {
        return false;
    }
    if (!job.outputPath.empty() && !isValidShellWorkerJobFilePath(std::filesystem::path(job.outputPath))) {
        return false;
    }
    if (equalsAsciiIgnoreCaseW(job.action, L"thumbnail")) {
        if (job.outputPath.empty()) return false;
        if (job.requestedSizePx == 0 || job.requestedSizePx > 4096u) return false;
    }
    return true;
}

bool OutOfProcessShellWorker::isWorkerBinaryAvailable() noexcept {
    try {
        if (g_insideShellWorkerProcess.load(std::memory_order_acquire) ||
            isCommandLineInsideShellWorker()) {
            return false;
        }

        const bool testModeBlocked =
            (isEnvFlagEnabled(L"TOOLS3000_TEST_MODE") || WinUtils::isAutomatedTestEnvironment()) &&
            !g_allowWorkerInTestModeOverride.load(std::memory_order_acquire) &&
            !isEnvFlagEnabled(L"TOOLS3000_ALLOW_SHELL_WORKER_IN_TEST");
        if (testModeBlocked) {
            return false;
        }

        const std::wstring exePath = resolveWorkerExecutablePath();
        if (exePath.empty()) return false;
        const DWORD attrs = GetFileAttributesW(exePath.c_str());
        return attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY) == 0;
    } catch (...) {
        return false;
    }
}

void OutOfProcessShellWorker::setAllowWorkerInTestModeForTesting(bool allow) noexcept {
    g_allowWorkerInTestModeOverride.store(allow, std::memory_order_release);
}

ShellExecuteJobResult OutOfProcessShellWorker::executeShellTargetOutOfProcess(
    const ShellExecuteJobSpec& spec) {
    ShellExecuteJobResult result{};
    if (spec.file.empty() || !isWorkerBinaryAvailable()) {
        return result;
    }

    const std::wstring exePath = resolveWorkerExecutablePath();
    if (exePath.empty()) {
        return result;
    }

    const std::filesystem::path tempDir = ensureWorkerTempDirectory();
    const std::wstring stem = nextJobStem(L"shw_exec");
    const std::filesystem::path jobPath = tempDir / (stem + L"_in.json");
    const std::filesystem::path outPath = tempDir / (stem + L"_out.json");

    ShellWorkerJobPayload payload{};
    payload.action = L"execute";
    payload.file = spec.file;
    payload.args = spec.args;
    payload.workingDir = spec.workingDir;
    payload.verb = spec.verb;
    payload.outputPath = outPath.wstring();
    payload.suppressUiErrors = spec.suppressUiErrors;
    payload.timeoutMs = spec.timeoutMs > 0 ? spec.timeoutMs : kDefaultExecuteTimeoutMs;

    if (!validateShellWorkerJobPayload(payload)) {
        return result;
    }

    const std::string jobBytes = serializeShellWorkerJobJson(payload);
    if (!WinUtils::atomicWriteFileWithFlush(jobPath.wstring(), jobBytes)) {
        return result;
    }

    const bool wantUnelevated =
        spec.preferUnelevated &&
        shouldRunShellWorkerUnelevated(WinUtils::isCurrentProcessElevated(), L"execute", spec.verb);

    PROCESS_INFORMATION pi{};
    DWORD spawnErr = ERROR_SUCCESS;
    if (!spawnWorkerProcess(
            exePath, L"shell-action", jobPath, wantUnelevated, /*createSuspended=*/false, pi, &spawnErr)) {
        std::error_code ignoreEc;
        std::filesystem::remove(jobPath, ignoreEc);
        std::filesystem::remove(outPath, ignoreEc);
        result.lastError = spawnErr;
        LOG_WARN("OutOfProcessShellWorker: failed to spawn shell-action execute worker (err={})", spawnErr);
        return result;
    }

    result.workerSpawned = true;
    AllowSetForegroundWindow(pi.dwProcessId);
    AllowSetForegroundWindow(ASFW_ANY);
    CloseHandle(pi.hThread);

    uint32_t waitBudgetMs = spec.timeoutMs > 0 ? spec.timeoutMs : kDefaultExecuteTimeoutMs;
    const auto& dispatcher = MainThreadDispatcher::instance();
    if (dispatcher.isInitialized() && dispatcher.isOwnerThread()) {
        waitBudgetMs = (std::min)(waitBudgetMs, kUiThreadExecuteTimeoutCapMs);
    }

    const bool completed = waitForProcessHandleBounded(pi.hProcess, static_cast<DWORD>(waitBudgetMs));
    CloseHandle(pi.hProcess);

    if (!completed) {
        // 超时后仅释放子进程句柄，绝不在主进程内 detach 游离 COM 线程；
        // 短命子进程继续在隔离进程空间内完成慢启动或 UAC 交互后自行退出。
        result.completedInTime = false;
        result.success = true;
        result.lastError = ERROR_SUCCESS;
        LOG_WARN("OutOfProcessShellWorker: execute worker exceeded {}ms budget; detached child process remains isolated",
                 waitBudgetMs);
        return result;
    }

    result.completedInTime = true;
    std::error_code ignoreEc;
    std::filesystem::remove(jobPath, ignoreEc);

    std::string outText;
    if (readAllTextFromFile(outPath, outText)) {
        try {
            const nlohmann::json outJson = nlohmann::json::parse(outText);
            result.success = outJson.value("success", false);
            result.lastError = static_cast<DWORD>(outJson.value("lastError", uint32_t{0}));
        } catch (const std::exception& ex) {
            LOG_WARN("OutOfProcessShellWorker: failed to parse execute worker result JSON: {}", ex.what());
            result.success = false;
            result.lastError = ERROR_INVALID_DATA;
        }
    } else {
        result.success = false;
        result.lastError = ERROR_GEN_FAILURE;
    }
    std::filesystem::remove(outPath, ignoreEc);
    return result;
}

bool OutOfProcessShellWorker::executeShellTarget(const ShellExecuteJobSpec& spec) {
    if (spec.file.empty()) return false;

    if (isWorkerBinaryAvailable()) {
        const auto oopRes = executeShellTargetOutOfProcess(spec);
        if (oopRes.workerSpawned) {
            return oopRes.completedInTime ? oopRes.success : true;
        }
    }

    // 仅当 Worker 不可用（如单元测试进程）或子进程拉起失败时，回退至受控有界 STA 工作队列
    const auto& dispatcher = MainThreadDispatcher::instance();
    const bool onUiThread = dispatcher.isInitialized() && dispatcher.isOwnerThread();
    const auto waitBudget = std::chrono::milliseconds(
        onUiThread ? shell_launch_detail::kUiShellWaitBudgetMs
                   : shell_launch_detail::kWorkerShellWaitBudgetMs);

    const auto outcome = shell_launch_detail::BoundedShellWorker::instance().runBounded(
        [spec](DWORD& outErr) -> bool {
            AllowSetForegroundWindow(ASFW_ANY);
            SHELLEXECUTEINFOW sei{};
            sei.cbSize = sizeof(sei);
            sei.fMask = SEE_MASK_ASYNCOK | (spec.suppressUiErrors ? SEE_MASK_FLAG_NO_UI : 0u);
            sei.lpVerb = spec.verb.empty() ? nullptr : spec.verb.c_str();
            sei.lpFile = spec.file.c_str();
            sei.lpParameters = spec.args.empty() ? nullptr : spec.args.c_str();
            sei.lpDirectory = spec.workingDir.empty() ? nullptr : spec.workingDir.c_str();
            sei.nShow = SW_SHOWNORMAL;
            if (ShellExecuteExW(&sei) != FALSE) {
                return true;
            }
            outErr = GetLastError();
            return false;
        },
        waitBudget);

    if (outcome.queueFull) {
        LOG_WARN("OutOfProcessShellWorker: fallback bounded shell queue saturated for target={}",
                 WinUtils::wstringToUtf8(spec.file));
        return false;
    }
    return outcome.completedInTime ? outcome.success : true;
}

bool OutOfProcessShellWorker::showFilePropertiesOutOfProcess(const std::wstring& filePath) {
    if (filePath.empty() || !isWorkerBinaryAvailable()) {
        return false;
    }
    if (GetFileAttributesW(filePath.c_str()) == INVALID_FILE_ATTRIBUTES) {
        return false;
    }

    const std::wstring exePath = resolveWorkerExecutablePath();
    if (exePath.empty()) return false;

    const std::filesystem::path tempDir = ensureWorkerTempDirectory();
    const std::wstring stem = nextJobStem(L"shw_prop");
    const std::filesystem::path jobPath = tempDir / (stem + L"_in.json");

    ShellWorkerJobPayload payload{};
    payload.action = L"properties";
    payload.file = filePath;
    payload.verb = L"properties";
    payload.themeMode = readCurrentThemeModeSafe();
    payload.suppressUiErrors = true;

    if (!validateShellWorkerJobPayload(payload)) {
        return false;
    }
    if (!WinUtils::atomicWriteFileWithFlush(jobPath.wstring(), serializeShellWorkerJobJson(payload))) {
        return false;
    }

    const bool wantUnelevated = shouldRunShellWorkerUnelevated(
        WinUtils::isCurrentProcessElevated(), L"properties", L"properties");

    PROCESS_INFORMATION pi{};
    DWORD spawnErr = ERROR_SUCCESS;
    if (!spawnWorkerProcess(
            exePath, L"shell-action", jobPath, wantUnelevated, /*createSuspended=*/false, pi, &spawnErr)) {
        std::error_code ignoreEc;
        std::filesystem::remove(jobPath, ignoreEc);
        LOG_WARN("OutOfProcessShellWorker: failed to spawn properties worker (err={})", spawnErr);
        return false;
    }

    AllowSetForegroundWindow(pi.dwProcessId);
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
    return true;
}

void OutOfProcessShellWorker::cancelActiveContextMenuWorker() noexcept {
    cancelTrackedMenuWorker(/*forceTerminateAll=*/true);
}

bool OutOfProcessShellWorker::showContextMenuOutOfProcess(const std::wstring& path,
                                                          int screenX,
                                                          int screenY,
                                                          bool extendedVerbs,
                                                          HWND ownerHint) {
    if (path.empty() || !isWorkerBinaryAvailable()) {
        return false;
    }

    const std::wstring exePath = resolveWorkerExecutablePath();
    if (exePath.empty()) return false;

    // 先清理前一个可能滞留/僵死的菜单 Worker，避免桌面堆叠多个孤儿右键菜单
    cancelTrackedMenuWorker(/*forceTerminateAll=*/false);

    const std::filesystem::path tempDir = ensureWorkerTempDirectory();
    const std::wstring stem = nextJobStem(L"shw_menu");
    const std::filesystem::path jobPath = tempDir / (stem + L"_in.json");

    ShellWorkerJobPayload payload{};
    payload.action = L"context-menu";
    payload.file = path;
    payload.screenX = screenX;
    payload.screenY = screenY;
    payload.extendedVerbs = extendedVerbs;
    payload.themeMode = readCurrentThemeModeSafe();
    payload.ownerHintHwnd = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(ownerHint));

    if (!validateShellWorkerJobPayload(payload)) {
        return false;
    }
    if (!WinUtils::atomicWriteFileWithFlush(jobPath.wstring(), serializeShellWorkerJobJson(payload))) {
        return false;
    }

    const bool wantUnelevated = shouldRunShellWorkerUnelevated(
        WinUtils::isCurrentProcessElevated(), L"context-menu", L"");

    PROCESS_INFORMATION pi{};
    DWORD spawnErr = ERROR_SUCCESS;
    if (!spawnWorkerProcess(
            exePath, L"shell-menu", jobPath, wantUnelevated, /*createSuspended=*/false, pi, &spawnErr)) {
        std::error_code ignoreEc;
        std::filesystem::remove(jobPath, ignoreEc);
        LOG_WARN("OutOfProcessShellWorker: failed to spawn shell-menu worker (err={})", spawnErr);
        return false;
    }

    AllowSetForegroundWindow(pi.dwProcessId);
    AllowSetForegroundWindow(ASFW_ANY);
    CloseHandle(pi.hThread);

    HANDLE replacedHandle = nullptr;
    {
        std::lock_guard<std::mutex> lock(g_activeMenuWorkerMutex);
        replacedHandle = g_activeMenuWorkerProcess;
        g_activeMenuWorkerPid = pi.dwProcessId;
        g_activeMenuWorkerProcess = pi.hProcess;
    }
    if (replacedHandle) {
        CloseHandle(replacedHandle);
    }
    return true;
}

bool OutOfProcessShellWorker::extractShellThumbnailOutOfProcess(const std::wstring& filePath,
                                                                uint32_t requestedSizePx,
                                                                uint32_t timeoutMs,
                                                                uint32_t& outWidth,
                                                                uint32_t& outHeight,
                                                                std::string& outPngDataUri) {
    outWidth = 0;
    outHeight = 0;
    outPngDataUri.clear();

    if (filePath.empty() || !isWorkerBinaryAvailable()) {
        return false;
    }

    const std::wstring exePath = resolveWorkerExecutablePath();
    if (exePath.empty()) return false;

    const std::filesystem::path tempDir = ensureWorkerTempDirectory();
    const std::wstring stem = nextJobStem(L"shw_thumb");
    const std::filesystem::path jobPath = tempDir / (stem + L"_in.json");
    const std::filesystem::path outPath = tempDir / (stem + L"_out.json");

    struct ScopedTempCleanup {
        std::filesystem::path a;
        std::filesystem::path b;
        ~ScopedTempCleanup() noexcept {
            std::error_code ignoreEc;
            std::filesystem::remove(a, ignoreEc);
            std::filesystem::remove(b, ignoreEc);
        }
    } cleanup{jobPath, outPath};

    const uint32_t clampedReq = std::clamp(requestedSizePx, kMinThumbnailSizePx, kMaxThumbnailSizePx);
    const uint32_t effectiveTimeoutMs = std::clamp(timeoutMs, kMinThumbnailTimeoutMs, kMaxThumbnailTimeoutMs);

    ShellWorkerJobPayload payload{};
    payload.action = L"thumbnail";
    payload.file = filePath;
    payload.outputPath = outPath.wstring();
    payload.requestedSizePx = clampedReq;
    payload.timeoutMs = effectiveTimeoutMs;

    if (!validateShellWorkerJobPayload(payload)) {
        return false;
    }
    if (!WinUtils::atomicWriteFileWithFlush(jobPath.wstring(), serializeShellWorkerJobJson(payload))) {
        return false;
    }

    const bool wantUnelevated = shouldRunShellWorkerUnelevated(
        WinUtils::isCurrentProcessElevated(), L"thumbnail", L"");

    PROCESS_INFORMATION pi{};
    DWORD spawnErr = ERROR_SUCCESS;
    if (!spawnWorkerProcess(
            exePath, L"shell-action", jobPath, wantUnelevated, /*createSuspended=*/true, pi, &spawnErr)) {
        LOG_WARN("OutOfProcessShellWorker: failed to spawn thumbnail worker (err={})", spawnErr);
        return false;
    }

    // 挂载 JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE 隔离沙箱：第三方缩略图扩展卡死时关闭 Job 即干净清杀
    HANDLE hJob = createKillOnCloseJobForChild(pi.hProcess);
    ResumeThread(pi.hThread);
    CloseHandle(pi.hThread);

    const bool completed = waitForProcessHandleBounded(pi.hProcess, static_cast<DWORD>(effectiveTimeoutMs));
    if (!completed) {
        LOG_WARN("OutOfProcessShellWorker: thumbnail worker timed out after {}ms (pid={}), terminating job",
                 effectiveTimeoutMs, pi.dwProcessId);
        if (hJob) {
            CloseHandle(hJob);
            hJob = nullptr;
        } else {
            TerminateProcess(pi.hProcess, ERROR_TIMEOUT);
        }
        WaitForSingleObject(pi.hProcess, kThumbnailTerminateWaitMs);
        CloseHandle(pi.hProcess);
        return false;
    }

    DWORD exitCode = 1;
    GetExitCodeProcess(pi.hProcess, &exitCode);
    CloseHandle(pi.hProcess);
    if (hJob) {
        CloseHandle(hJob);
    }

    std::error_code ec;
    if (exitCode != 0 || !std::filesystem::exists(outPath, ec)) {
        return false;
    }

    std::string outText;
    if (!readAllTextFromFile(outPath, outText)) {
        return false;
    }

    try {
        const nlohmann::json outJson = nlohmann::json::parse(outText);
        if (!outJson.is_object() || !outJson.value("ok", false)) {
            return false;
        }
        const uint32_t w = outJson.value("width", 0u);
        const uint32_t h = outJson.value("height", 0u);
        std::string uri = outJson.value("dataUri", std::string{});
        if (w == 0 || h == 0 || uri.empty()) {
            return false;
        }
        outWidth = w;
        outHeight = h;
        outPngDataUri = std::move(uri);
        return true;
    } catch (const std::exception& ex) {
        LOG_WARN("OutOfProcessShellWorker: failed to parse thumbnail worker result: {}", ex.what());
        return false;
    }
}

int OutOfProcessShellWorker::runShellActionWorkerFromJobFile(const std::filesystem::path& jobFilePath) {
    ScopedInsideShellWorkerGuard insideGuard;

    std::error_code ec;
    if (!isValidShellWorkerJobFilePath(jobFilePath) || !std::filesystem::exists(jobFilePath, ec)) {
        return 2;
    }

    std::string rawText;
    const bool readOk = readAllTextFromFile(jobFilePath, rawText);
    // 读取完毕立刻清理任务描述文件，防止后续第三方 Shell 扩展异常崩溃残留临时 JSON
    std::filesystem::remove(jobFilePath, ec);
    if (!readOk) {
        return 3;
    }

    ShellWorkerJobPayload job{};
    if (!deserializeShellWorkerJobJson(rawText, job)) {
        return 4;
    }

    if (equalsAsciiIgnoreCaseW(job.action, L"execute")) {
        ScopedOleGuard oleGuard;
        AllowSetForegroundWindow(ASFW_ANY);

        SHELLEXECUTEINFOW sei{};
        sei.cbSize = sizeof(sei);
        sei.fMask = SEE_MASK_ASYNCOK | (job.suppressUiErrors ? SEE_MASK_FLAG_NO_UI : 0u);
        sei.lpVerb = job.verb.empty() ? nullptr : job.verb.c_str();
        sei.lpFile = job.file.c_str();
        sei.lpParameters = job.args.empty() ? nullptr : job.args.c_str();
        sei.lpDirectory = job.workingDir.empty() ? nullptr : job.workingDir.c_str();
        sei.nShow = SW_SHOWNORMAL;

        const bool ok = ShellExecuteExW(&sei) != FALSE;
        const DWORD err = ok ? ERROR_SUCCESS : GetLastError();

        if (!job.outputPath.empty()) {
            const nlohmann::json outDoc = {
                {"success", ok},
                {"lastError", static_cast<uint32_t>(err)},
            };
            const std::string payload =
                outDoc.dump(-1, ' ', false, nlohmann::json::error_handler_t::replace);
            (void)WinUtils::atomicWriteFileWithFlush(job.outputPath, payload);
        }
        return 0;
    }

    if (equalsAsciiIgnoreCaseW(job.action, L"properties")) {
        ScopedOleGuard oleGuard;
        if (!job.themeMode.empty()) {
            WinUtils::applyNativeMenuTheme(job.themeMode);
        }
        AllowSetForegroundWindow(ASFW_ANY);

        SHELLEXECUTEINFOW sei{};
        sei.cbSize = sizeof(sei);
        sei.fMask = SEE_MASK_INVOKEIDLIST | SEE_MASK_FLAG_NO_UI;
        sei.lpVerb = L"properties";
        sei.lpFile = job.file.c_str();
        sei.nShow = SW_SHOWNORMAL;

        if (ShellExecuteExW(&sei) == FALSE) {
            return 5;
        }

        pumpUntilProcessTopLevelWindowsClose(
            kPropertiesMaxLifetimeMs,
            kPropertiesInitialAppearGraceMs,
            kPropertiesCloseDebounceMs);
        return 0;
    }

    if (equalsAsciiIgnoreCaseW(job.action, L"thumbnail")) {
        const uint32_t clampedSize = std::clamp(job.requestedSizePx, kMinThumbnailSizePx, kMaxThumbnailSizePx);
        const uint32_t clampedTimeout = std::clamp(job.timeoutMs, kMinThumbnailTimeoutMs, kMaxThumbnailTimeoutMs);
        // g_insideShellWorkerProcess == true 保证此处走本隔离子进程内的 STA 缩略图提取，绝不自递归派生
        const DesignImagePreviewResult res =
            DesignAndCadPreview::extractShellThumbnailPng(job.file, clampedSize, clampedTimeout);

        const nlohmann::json outDoc = {
            {"ok", res.ok},
            {"width", res.width},
            {"height", res.height},
            {"dataUri", res.dataUri},
        };
        const std::string payload =
            outDoc.dump(-1, ' ', false, nlohmann::json::error_handler_t::replace);
        if (!WinUtils::atomicWriteFileWithFlush(job.outputPath, payload)) {
            return 7;
        }
        return res.ok ? 0 : 1;
    }

    return 6;
}

int OutOfProcessShellWorker::runShellMenuWorkerFromJobFile(const std::filesystem::path& jobFilePath) {
    ScopedInsideShellWorkerGuard insideGuard;

    std::error_code ec;
    if (!isValidShellWorkerJobFilePath(jobFilePath) || !std::filesystem::exists(jobFilePath, ec)) {
        return 2;
    }

    std::string rawText;
    const bool readOk = readAllTextFromFile(jobFilePath, rawText);
    std::filesystem::remove(jobFilePath, ec);
    if (!readOk) {
        return 3;
    }

    ShellWorkerJobPayload job{};
    if (!deserializeShellWorkerJobJson(rawText, job)) {
        return 4;
    }
    if (!equalsAsciiIgnoreCaseW(job.action, L"context-menu")) {
        return 5;
    }

    const bool ok = ShellContextMenuService::runStandaloneMenuSessionInCurrentThread(
        job.file, job.screenX, job.screenY, job.extendedVerbs, job.themeMode);
    return ok ? 0 : 1;
}

}  // namespace tools3000::core
