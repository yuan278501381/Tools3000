#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// WinUtilsShellWorkers.h — 无 COM 令牌降权进程启动与受控有界单通道工作队列
//
// 供 src/core/utils/WinUtilsShell.cpp 与 src/ui/NativeUiHostClient.cpp 复用：
//   1. tryCreateProcessUnelevatedViaShellToken / tryCreateProcessDirect：
//      原生 Medium IL 令牌降权与进程外物理隔离启动（零 COM、零第三方扩展、耗时 < 3ms）；
//   2. BoundedShellWorker：有界单通道常驻 STA 兜底队列（彻底消灭 std::thread::detach() 游离 COM 线程）。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_WINUTILSSHELLWORKERS_H
#define TOOLS3000_CORE_UTILS_WINUTILSSHELLWORKERS_H

#include "core/utils/WinUtilsInternal.h"

#include <windows.h>
#include <chrono>
#include <condition_variable>
#include <deque>
#include <functional>
#include <memory>
#include <mutex>
#include <string>

namespace tools3000::core::shell_launch_detail {

constexpr DWORD kWorkerShutdownWaitMs = 250u;
constexpr size_t kBoundedShellQueueMaxDepth = 32u;
constexpr int64_t kUiShellWaitBudgetMs = 180;
constexpr int64_t kWorkerShellWaitBudgetMs = 1500;
constexpr int64_t kArkeSelectWaitDeadlineMs = 1600;
constexpr int kArkeSelectMaxAttempts = 3;
constexpr DWORD kArkeSelectPollSleepMs = 50u;
constexpr DWORD kArkeSelectRetrySleepMs = 80u;

struct ScopedKernelHandle {
    HANDLE handle = nullptr;
    ScopedKernelHandle() noexcept = default;
    explicit ScopedKernelHandle(HANDLE h) noexcept : handle(h) {}
    ~ScopedKernelHandle() noexcept {
        if (handle && handle != INVALID_HANDLE_VALUE) {
            CloseHandle(handle);
        }
    }
    ScopedKernelHandle(const ScopedKernelHandle&) = delete;
    ScopedKernelHandle& operator=(const ScopedKernelHandle&) = delete;
    HANDLE get() const noexcept { return handle; }
    explicit operator bool() const noexcept { return handle && handle != INVALID_HANDLE_VALUE; }
};

inline std::wstring resolveSystemExplorerExePath() {
    wchar_t winDir[MAX_PATH]{};
    const UINT len = GetWindowsDirectoryW(winDir, static_cast<UINT>(std::size(winDir)));
    if (len > 0 && len < std::size(winDir)) {
        std::wstring p(winDir, len);
        if (!p.empty() && p.back() != L'\\') p.push_back(L'\\');
        p += L"explorer.exe";
        if (GetFileAttributesW(p.c_str()) != INVALID_FILE_ATTRIBUTES) {
            return p;
        }
    }
    return L"C:\\Windows\\explorer.exe";
}

inline void enablePrivilegeIfPresent(HANDLE hToken, const wchar_t* privilegeName) noexcept {
    LUID luid{};
    if (!LookupPrivilegeValueW(nullptr, privilegeName, &luid)) return;
    TOKEN_PRIVILEGES tp{};
    tp.PrivilegeCount = 1;
    tp.Privileges[0].Luid = luid;
    tp.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
    AdjustTokenPrivileges(hToken, FALSE, &tp, sizeof(tp), nullptr, nullptr);
}

inline void ensureTokenLaunchPrivilegesOnce() noexcept {
    static std::once_flag s_once;
    std::call_once(s_once, []() {
        HANDLE rawSelfToken = nullptr;
        if (OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &rawSelfToken) &&
            rawSelfToken) {
            ScopedKernelHandle selfToken(rawSelfToken);
            enablePrivilegeIfPresent(selfToken.get(), SE_INCREASE_QUOTA_NAME);
            enablePrivilegeIfPresent(selfToken.get(), SE_IMPERSONATE_NAME);
        }
    });
}

/// 判断指定令牌是否处于管理员提权态（仅需 TOKEN_QUERY）
inline bool isTokenElevated(HANDLE hToken) noexcept {
    if (!hToken) return false;
    TOKEN_ELEVATION elev{};
    DWORD retLen = 0;
    if (!GetTokenInformation(hToken, TokenElevation, &elev, sizeof(elev), &retLen)) {
        return false;
    }
    return elev.TokenIsElevated != 0;
}

/// 严格校验两个访问令牌是否属于同一 Windows 用户 SID（Fail-Closed：任一查询失败返回 false）。
/// 用于防范「标准桌面用户 UserA + 另一管理员账户 AdminB 跨账户 UAC 提权」场景下，
/// 将 AdminB 环境变量/命名管道 DACL 错误透传给 UserA 进程导致的管道拒绝访问与配置文件隔离失效 (#466)。
inline bool areTokensSameUser(HANDLE hTokenA, HANDLE hTokenB) noexcept {
    if (!hTokenA || !hTokenB) return false;
    auto queryUserBuf = [](HANDLE hTok, std::vector<uint8_t>& out) noexcept -> const TOKEN_USER* {
        DWORD needed = 0;
        (void)GetTokenInformation(hTok, TokenUser, nullptr, 0, &needed);
        if (needed < sizeof(TOKEN_USER) || needed > 64u * 1024u) {
            return nullptr;
        }
        try {
            out.assign(needed, 0);
        } catch (...) {
            return nullptr;
        }
        if (!GetTokenInformation(hTok, TokenUser, out.data(), needed, &needed)) {
            return nullptr;
        }
        const auto* tu = reinterpret_cast<const TOKEN_USER*>(out.data());
        return (tu && tu->User.Sid) ? tu : nullptr;
    };
    std::vector<uint8_t> bufA;
    std::vector<uint8_t> bufB;
    const TOKEN_USER* userA = queryUserBuf(hTokenA, bufA);
    const TOKEN_USER* userB = queryUserBuf(hTokenB, bufB);
    if (!userA || !userB) return false;
    return EqualSid(userA->User.Sid, userB->User.Sid) != FALSE;
}

/// 纯原生无 COM 复制桌面 Shell 进程 (explorer.exe) 的主令牌（供 Medium IL 降权进程创建复用）
inline bool tryDuplicateShellPrimaryToken(HANDLE& outPrimaryToken,
                                          DWORD* outLastError = nullptr) noexcept {
    outPrimaryToken = nullptr;
    if (outLastError) *outLastError = ERROR_SUCCESS;
    ensureTokenLaunchPrivilegesOnce();

    const HWND shellWnd = GetShellWindow();
    if (!shellWnd) {
        if (outLastError) *outLastError = ERROR_FILE_NOT_FOUND;
        return false;
    }
    DWORD shellPid = 0;
    GetWindowThreadProcessId(shellWnd, &shellPid);
    if (shellPid == 0 || shellPid == GetCurrentProcessId()) {
        if (outLastError) *outLastError = ERROR_ACCESS_DENIED;
        return false;
    }

    ScopedKernelHandle hShellProc(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, shellPid));
    if (!hShellProc) {
        hShellProc.handle = OpenProcess(PROCESS_QUERY_INFORMATION, FALSE, shellPid);
    }
    if (!hShellProc) {
        if (outLastError) *outLastError = GetLastError();
        return false;
    }

    HANDLE rawShellToken = nullptr;
    if (!OpenProcessToken(hShellProc.get(), TOKEN_DUPLICATE, &rawShellToken) || !rawShellToken) {
        if (outLastError) *outLastError = GetLastError();
        return false;
    }
    ScopedKernelHandle hShellToken(rawShellToken);

    HANDLE rawPrimaryToken = nullptr;
    constexpr DWORD kDesiredPrimaryAccess =
        TOKEN_QUERY | TOKEN_DUPLICATE | TOKEN_ASSIGN_PRIMARY | TOKEN_ADJUST_DEFAULT | TOKEN_ADJUST_SESSIONID;
    if (!DuplicateTokenEx(
            hShellToken.get(), kDesiredPrimaryAccess, nullptr, SecurityImpersonation, TokenPrimary, &rawPrimaryToken)) {
        if (!DuplicateTokenEx(
                hShellToken.get(), MAXIMUM_ALLOWED, nullptr, SecurityImpersonation, TokenPrimary, &rawPrimaryToken)) {
            if (outLastError) *outLastError = GetLastError();
            return false;
        }
    }
    outPrimaryToken = rawPrimaryToken;
    return true;
}

struct ScopedEnvironmentStrings {
    LPWCH block = nullptr;

    explicit ScopedEnvironmentStrings(LPWCH b = nullptr) noexcept : block(b) {}
    ~ScopedEnvironmentStrings() noexcept {
        if (block) {
            FreeEnvironmentStringsW(block);
        }
    }

    ScopedEnvironmentStrings(const ScopedEnvironmentStrings&) = delete;
    ScopedEnvironmentStrings& operator=(const ScopedEnvironmentStrings&) = delete;

    LPVOID get() const noexcept { return static_cast<LPVOID>(block); }
};

/// 组合降权进程创建标志：当透传 Unicode 环境变量块时强制附带 CREATE_UNICODE_ENVIRONMENT
inline constexpr DWORD resolveUnelevatedCreationFlags(DWORD baseFlags, bool hasUnicodeEnv) noexcept {
    return hasUnicodeEnv ? (baseFlags | CREATE_UNICODE_ENVIRONMENT) : baseFlags;
}

/// 纯原生无 COM Medium IL 令牌降权进程创建（返回完整 PROCESS_INFORMATION 供调用方挂载 Job Object）。
/// 架构约束：
///   1. 绝不设置 STARTF_USESHOWWINDOW / SW_HIDE（防止 Windows 劫持 GPUI 首窗永久隐身）；
///   2. 保持调用方指定的 creationFlags（如 CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB），
///      若因嵌套 Job 或 seclogon 约束失败且含 CREATE_BREAKAWAY_FROM_JOB，自动剥离该标志重试（保留 CREATE_NO_WINDOW）；
///   3. 依次尝试 CreateProcessWithTokenW -> CreateProcessAsUserW（零 COM、零游离线程）；
///   4. 当 inheritCallerEnvironment=true 时透传当前进程的 Unicode 环境变量块（附带 CREATE_UNICODE_ENVIRONMENT），
///      防止 CreateProcessWithTokenW(lpEnvironment=nullptr) 退回默认用户注册表环境而丢失 LOCALAPPDATA / APPDATA / 便携与沙箱配置；
///   5. 若桌面 Shell (explorer.exe) 自身意外处于提权态，直接返回 false 交由调用方走标准回退；
///   6. 成功时将 pi.hProcess / pi.hThread 完整所有权移交给调用方，并提前授予前景激活权。
inline bool tryCreateProcessUnelevatedViaShellToken(const std::wstring& appName,
                                                    const std::wstring& cmdLine,
                                                    const std::wstring& workingDir,
                                                    DWORD creationFlags,
                                                    PROCESS_INFORMATION& outPi,
                                                    DWORD* outLastError = nullptr,
                                                    bool inheritCallerEnvironment = false,
                                                    bool requireSameUser = false) noexcept {
    ZeroMemory(&outPi, sizeof(outPi));
    if (outLastError) *outLastError = ERROR_SUCCESS;

    HANDLE rawPrimaryToken = nullptr;
    if (!tryDuplicateShellPrimaryToken(rawPrimaryToken, outLastError) || !rawPrimaryToken) {
        return false;
    }
    ScopedKernelHandle hPrimaryToken(rawPrimaryToken);

    // 确认复制的桌面 Shell 令牌确为非提权 Medium IL；若极罕见 explorer.exe 自身提权则交由调用方标准回退
    if (isTokenElevated(hPrimaryToken.get())) {
        if (outLastError) *outLastError = ERROR_ACCESS_DENIED;
        return false;
    }

    // 跨账户 UAC 防护 (#466)：当要求同用户身份时（如托管 UI 宿主），严禁将管理员 B 的环境变量/管道 DACL
    // 错配给桌面标准用户 A，直接返回 ERROR_LOGON_TYPE_NOT_GRANTED 交由调用方走标准同账户启动回退。
    if (requireSameUser) {
        HANDLE rawSelfToken = nullptr;
        if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &rawSelfToken) || !rawSelfToken) {
            if (outLastError) *outLastError = GetLastError();
            return false;
        }
        ScopedKernelHandle hSelfToken(rawSelfToken);
        if (!areTokensSameUser(hSelfToken.get(), hPrimaryToken.get())) {
            if (outLastError) *outLastError = ERROR_LOGON_TYPE_NOT_GRANTED;
            return false;
        }
    }

    const wchar_t* appPtr = appName.empty() ? nullptr : appName.c_str();
    const wchar_t* dirPtr = workingDir.empty() ? nullptr : workingDir.c_str();

    // 严禁设置 STARTF_USESHOWWINDOW | SW_HIDE，保证 GUI 宿主首窗正常显现
    STARTUPINFOW si{};
    si.cb = sizeof(si);

    ScopedEnvironmentStrings callerEnv(inheritCallerEnvironment ? GetEnvironmentStringsW() : nullptr);
    LPVOID envPtr = callerEnv.get();
    const DWORD effectiveFlags = resolveUnelevatedCreationFlags(creationFlags, envPtr != nullptr);
    const DWORD fallbackFlags = effectiveFlags & ~static_cast<DWORD>(CREATE_BREAKAWAY_FROM_JOB);
    const bool hasBreakaway = (effectiveFlags & CREATE_BREAKAWAY_FROM_JOB) != 0;

    auto tryWithToken = [&](DWORD flags, DWORD& errOut) -> bool {
        std::wstring mutableCmd = cmdLine;
        wchar_t* cmdPtr = mutableCmd.empty() ? nullptr : mutableCmd.data();
        PROCESS_INFORMATION pi{};
        if (CreateProcessWithTokenW(
                hPrimaryToken.get(), LOGON_WITH_PROFILE, appPtr, cmdPtr, flags, envPtr, dirPtr, &si, &pi)) {
            AllowSetForegroundWindow(pi.dwProcessId);
            outPi = pi;
            return true;
        }
        errOut = GetLastError();
        return false;
    };

    DWORD errToken = ERROR_SUCCESS;
    if (tryWithToken(effectiveFlags, errToken)) {
        return true;
    }
    if (errToken == ERROR_ELEVATION_REQUIRED) {
        if (outLastError) *outLastError = errToken;
        return false;
    }
    if (hasBreakaway && tryWithToken(fallbackFlags, errToken)) {
        return true;
    }
    if (errToken == ERROR_ELEVATION_REQUIRED) {
        if (outLastError) *outLastError = errToken;
        return false;
    }

    // 当 Secondary Logon 服务 (seclogon) 被禁用时，无感回退 CreateProcessAsUserW
    auto tryAsUser = [&](DWORD flags, DWORD& errOut) -> bool {
        std::wstring mutableCmd = cmdLine;
        wchar_t* cmdPtr = mutableCmd.empty() ? nullptr : mutableCmd.data();
        PROCESS_INFORMATION pi{};
        if (CreateProcessAsUserW(
                hPrimaryToken.get(), appPtr, cmdPtr, nullptr, nullptr, FALSE, flags, envPtr, dirPtr, &si, &pi)) {
            AllowSetForegroundWindow(pi.dwProcessId);
            outPi = pi;
            return true;
        }
        errOut = GetLastError();
        return false;
    };

    DWORD errUser = ERROR_SUCCESS;
    if (tryAsUser(effectiveFlags, errUser)) {
        return true;
    }
    if (hasBreakaway && tryAsUser(fallbackFlags, errUser)) {
        return true;
    }

    if (outLastError) *outLastError = (errUser != ERROR_SUCCESS) ? errUser : errToken;
    return false;
}

/// 纯原生无 COM Medium IL 令牌降权进程创建（复制桌面 Shell 进程主令牌，支持 CreateProcessWithTokenW -> CreateProcessAsUserW 回退）
inline bool tryCreateProcessUnelevatedViaShellToken(const std::wstring& appName,
                                                    const std::wstring& cmdLine,
                                                    const std::wstring& workingDir,
                                                    int showCmd,
                                                    DWORD* outLastError = nullptr) noexcept {
    if (outLastError) *outLastError = ERROR_SUCCESS;
    HANDLE rawPrimaryToken = nullptr;
    if (!tryDuplicateShellPrimaryToken(rawPrimaryToken, outLastError) || !rawPrimaryToken) {
        return false;
    }
    ScopedKernelHandle hPrimaryToken(rawPrimaryToken);

    const wchar_t* appPtr = appName.empty() ? nullptr : appName.c_str();
    const wchar_t* dirPtr = workingDir.empty() ? nullptr : workingDir.c_str();
    STARTUPINFOW si{};
    si.cb = sizeof(si);
    si.dwFlags = STARTF_USESHOWWINDOW;
    si.wShowWindow = static_cast<WORD>(showCmd);

    std::wstring mutableCmd = cmdLine;
    wchar_t* cmdPtr = mutableCmd.empty() ? nullptr : mutableCmd.data();
    PROCESS_INFORMATION pi{};

    if (CreateProcessWithTokenW(
            hPrimaryToken.get(), LOGON_WITH_PROFILE, appPtr, cmdPtr, 0, nullptr, dirPtr, &si, &pi)) {
        AllowSetForegroundWindow(pi.dwProcessId);
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
        return true;
    }

    const DWORD errToken = GetLastError();
    if (errToken == ERROR_ELEVATION_REQUIRED) {
        if (outLastError) *outLastError = errToken;
        return false;
    }

    // 当 Secondary Logon 服务 (seclogon) 被禁用时，无感回退 CreateProcessAsUserW
    mutableCmd = cmdLine;
    cmdPtr = mutableCmd.empty() ? nullptr : mutableCmd.data();
    ZeroMemory(&pi, sizeof(pi));
    if (CreateProcessAsUserW(
            hPrimaryToken.get(), appPtr, cmdPtr, nullptr, nullptr, FALSE, 0, nullptr, dirPtr, &si, &pi)) {
        AllowSetForegroundWindow(pi.dwProcessId);
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
        return true;
    }

    if (outLastError) *outLastError = GetLastError();
    return false;
}

inline bool tryCreateProcessDirect(const std::wstring& appName,
                                   const std::wstring& cmdLine,
                                   const std::wstring& workingDir,
                                   int showCmd,
                                   DWORD* outLastError = nullptr) noexcept {
    if (outLastError) *outLastError = ERROR_SUCCESS;
    const wchar_t* appPtr = appName.empty() ? nullptr : appName.c_str();
    const wchar_t* dirPtr = workingDir.empty() ? nullptr : workingDir.c_str();
    std::wstring mutableCmd = cmdLine;
    wchar_t* cmdPtr = mutableCmd.empty() ? nullptr : mutableCmd.data();

    STARTUPINFOW si{};
    si.cb = sizeof(si);
    si.dwFlags = STARTF_USESHOWWINDOW;
    si.wShowWindow = static_cast<WORD>(showCmd);
    PROCESS_INFORMATION pi{};

    if (CreateProcessW(appPtr, cmdPtr, nullptr, nullptr, FALSE, 0, nullptr, dirPtr, &si, &pi)) {
        AllowSetForegroundWindow(pi.dwProcessId);
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
        return true;
    }
    if (outLastError) *outLastError = GetLastError();
    return false;
}

/// 有界单通道常驻 STA Shell 兜底工作队列（彻底替代 std::thread::detach() 游离 COM 线程）
class BoundedShellWorker {
public:
    struct TaskOutcome {
        bool completedInTime = false;
        bool success = false;
        DWORD lastError = ERROR_SUCCESS;
        bool queueFull = false;
    };

    static BoundedShellWorker& instance() {
        static BoundedShellWorker s_worker;
        return s_worker;
    }

    TaskOutcome runBounded(std::function<bool(DWORD&)> taskFn, std::chrono::milliseconds waitBudget) {
        auto result = std::make_shared<TaskResult>();
        {
            std::lock_guard<std::mutex> lock(m_state->mutex);
            if (m_state->stopping) return {true, false, ERROR_SHUTDOWN_IN_PROGRESS, false};
            if (m_state->queue.size() >= kBoundedShellQueueMaxDepth) return {true, false, ERROR_BUSY, true};
            ensureStartedLocked();
            if (!m_thread) return {true, false, ERROR_NOT_ENOUGH_MEMORY, false};
            m_state->queue.push_back(QueuedTask{std::move(taskFn), result});
        }
        m_state->cv.notify_one();

        std::unique_lock<std::mutex> rlock(result->mutex);
        const bool finished = result->cv.wait_for(rlock, waitBudget, [&result]() { return result->finished; });
        if (!finished) return {false, true, ERROR_SUCCESS, false};
        return {true, result->success, result->lastError, false};
    }

    bool enqueueFireAndForget(std::function<void()> taskFn) {
        std::lock_guard<std::mutex> lock(m_state->mutex);
        if (m_state->stopping || m_state->queue.size() >= kBoundedShellQueueMaxDepth) return false;
        ensureStartedLocked();
        if (!m_thread) return false;
        m_state->queue.push_back(QueuedTask{
            [fn = std::move(taskFn)](DWORD&) -> bool {
                fn();
                return true;
            },
            nullptr
        });
        m_state->cv.notify_one();
        return true;
    }

    ~BoundedShellWorker() {
        HANDLE threadToClose = nullptr;
        {
            std::lock_guard<std::mutex> lock(m_state->mutex);
            m_state->stopping = true;
            threadToClose = m_thread;
            m_thread = nullptr;
        }
        m_state->cv.notify_all();
        if (threadToClose) {
            WaitForSingleObject(threadToClose, kWorkerShutdownWaitMs);
            CloseHandle(threadToClose);
        }
    }

private:
    struct TaskResult {
        std::mutex mutex;
        std::condition_variable cv;
        bool finished = false;
        bool success = false;
        DWORD lastError = ERROR_SUCCESS;
    };

    struct QueuedTask {
        std::function<bool(DWORD&)> fn;
        std::shared_ptr<TaskResult> result;
    };

    struct State {
        std::mutex mutex;
        std::condition_variable cv;
        bool stopping = false;
        std::deque<QueuedTask> queue;
    };

    BoundedShellWorker() : m_state(std::make_shared<State>()) {}
    BoundedShellWorker(const BoundedShellWorker&) = delete;
    BoundedShellWorker& operator=(const BoundedShellWorker&) = delete;

    void ensureStartedLocked() {
        if (m_thread) return;
        auto* ctx = new std::shared_ptr<State>(m_state);
        m_thread = CreateThread(nullptr, 0, &BoundedShellWorker::threadProc, ctx, 0, nullptr);
        if (!m_thread) delete ctx;
    }

    static DWORD WINAPI threadProc(LPVOID param) {
        std::unique_ptr<std::shared_ptr<State>> stateHolder(
            static_cast<std::shared_ptr<State>*>(param));
        auto state = *stateHolder;
        stateHolder.reset();

        winutils_detail::ScopedStaComGuard comGuard;
        for (;;) {
            QueuedTask task;
            {
                std::unique_lock<std::mutex> lock(state->mutex);
                state->cv.wait(lock, [&state]() { return state->stopping || !state->queue.empty(); });
                if (state->stopping && state->queue.empty()) return 0;
                task = std::move(state->queue.front());
                state->queue.pop_front();
            }

            DWORD err = ERROR_SUCCESS;
            bool ok = false;
            try {
                if (task.fn) ok = task.fn(err);
            } catch (...) {
                ok = false;
                err = ERROR_GEN_FAILURE;
            }

            if (task.result) {
                {
                    std::lock_guard<std::mutex> rlock(task.result->mutex);
                    task.result->success = ok;
                    task.result->lastError = err;
                    task.result->finished = true;
                }
                task.result->cv.notify_all();
            }
        }
    }

    std::shared_ptr<State> m_state;
    HANDLE m_thread = nullptr;
};

}  // namespace tools3000::core::shell_launch_detail

#endif  // TOOLS3000_CORE_UTILS_WINUTILSSHELLWORKERS_H
