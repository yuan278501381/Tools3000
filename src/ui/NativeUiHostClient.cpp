// ─────────────────────────────────────────────────────────────────────────────
// NativeUiHostClient.cpp — Tools3000_GpuiHost.exe 双管道真全双工宿主通信实现
// ─────────────────────────────────────────────────────────────────────────────

#include "ui/NativeUiHostClient.h"
#include "ui/UiEnginePolicy.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/hotkey/MouseHook.h"
#include "core/ipc/MessageBridge.h"
#include "core/ipc/WindowKitController.h"
#include "core/logger/Logger.h"
#include "core/utils/ProcessShutdownCoordinator.h"
#include "core/utils/WinUtils.h"
#include "core/utils/WinUtilsShellWorkers.h"

#include <sddl.h>
#include <algorithm>
#include <array>
#include <chrono>
#include <cstring>
#include <vector>

namespace tools3000::ui {

namespace {

constexpr DWORD kPipeBufferBytes = 256u * 1024u;
constexpr uint64_t kCrashWindowMs = 10'000u;
constexpr size_t kMaxCrashesPerWindow = 5u;

bool isValidWindowsSidString(std::wstring_view sid) noexcept {
    // 标准 Windows 字符串 SID 规范：S-<Revision>-<IdentifierAuthority>(-<SubAuthority>)*
    // 严格仅允许前缀 "S-" 与数字/单连字符，100% 杜绝 SDDL 括号/分号注入
    if (sid.size() < 5u || sid.size() > 184u) {
        return false;
    }
    if (sid[0] != L'S' || sid[1] != L'-') {
        return false;
    }
    size_t dashCount = 0;
    bool prevWasDash = false;
    for (size_t i = 1; i < sid.size(); ++i) {
        const wchar_t ch = sid[i];
        if (ch == L'-') {
            if (prevWasDash || i + 1 == sid.size()) {
                return false;
            }
            ++dashCount;
            prevWasDash = true;
        } else if (ch >= L'0' && ch <= L'9') {
            prevWasDash = false;
        } else {
            return false;
        }
    }
    return dashCount >= 2u;
}

struct ScopedSecurityDescriptor {
    PSECURITY_DESCRIPTOR sd = nullptr;
    SECURITY_ATTRIBUTES sa{};
    bool mediumIlApplied = false;

    bool initCurrentUserMediumIl() {
        // 最小权限原则：精准放行同一登录用户 SID、本机管理员组与 SYSTEM，
        // 并将管道 Mandatory Label 设为 Medium (NO_WRITE_UP)，
        // 允许同用户 Medium IL GPUI 宿主双向连接，同时 100% 阻断其他用户与 Low IL / AppContainer 探测。
        const std::wstring userSid = queryCurrentProcessUserSidString();
        const std::wstring sddl = buildCurrentUserMediumIlPipeSddl(userSid);
        const bool usedMediumSddl = (sddl != kFallbackPipeSddl);

        if (ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.c_str(),
                SDDL_REVISION_1,
                &sd,
                nullptr)) {
            sa.nLength = sizeof(SECURITY_ATTRIBUTES);
            sa.lpSecurityDescriptor = sd;
            sa.bInheritHandle = FALSE;
            mediumIlApplied = usedMediumSddl;
            return true;
        }

        if (usedMediumSddl &&
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                kFallbackPipeSddl,
                SDDL_REVISION_1,
                &sd,
                nullptr)) {
            sa.nLength = sizeof(SECURITY_ATTRIBUTES);
            sa.lpSecurityDescriptor = sd;
            sa.bInheritHandle = FALSE;
            mediumIlApplied = false;
            return true;
        }
        return false;
    }

    ~ScopedSecurityDescriptor() {
        if (sd) {
            LocalFree(sd);
            sd = nullptr;
        }
    }
};

struct ScopedEventHandle {
    HANDLE handle = nullptr;

    explicit ScopedEventHandle(HANDLE h = nullptr) noexcept : handle(h) {}
    ~ScopedEventHandle() {
        if (handle) {
            CloseHandle(handle);
            handle = nullptr;
        }
    }
    ScopedEventHandle(const ScopedEventHandle&) = delete;
    ScopedEventHandle& operator=(const ScopedEventHandle&) = delete;

    HANDLE get() const noexcept { return handle; }
    explicit operator bool() const noexcept { return handle != nullptr; }
};

/// 异步 OVERLAPPED 管道握手：同时监听连接完成事件与子进程早退事件，彻底消除同步 ConnectNamedPipe 挂死
bool connectNamedPipeOverlapped(HANDLE hPipe, HANDLE hChildProcess, DWORD timeoutMs) noexcept {
    ScopedEventHandle ovEvent(CreateEventW(nullptr, TRUE, FALSE, nullptr));
    if (!ovEvent) {
        return false;
    }
    OVERLAPPED ov{};
    ov.hEvent = ovEvent.get();

    if (ConnectNamedPipe(hPipe, &ov)) {
        return true;
    }
    const DWORD err = GetLastError();
    if (err == ERROR_PIPE_CONNECTED) {
        return true;
    }
    if (err != ERROR_IO_PENDING) {
        return false;
    }

    HANDLE waitHandles[2] = { ovEvent.get(), hChildProcess };
    const DWORD waitCount = hChildProcess ? 2u : 1u;
    const DWORD waitRes = WaitForMultipleObjects(waitCount, waitHandles, FALSE, timeoutMs);
    if (waitRes == WAIT_OBJECT_0) {
        DWORD transferred = 0;
        return GetOverlappedResult(hPipe, &ov, &transferred, FALSE) != FALSE;
    }

    // 超时或子进程提前退出：先取消并等待内核回收 IRP，严防栈上 OVERLAPPED 悬垂
    (void)CancelIoEx(hPipe, &ov);
    DWORD dummy = 0;
    (void)GetOverlappedResult(hPipe, &ov, &dummy, TRUE);
    return false;
}

/// 带总截止短超时与即时停机唤醒的 OVERLAPPED 管道写：对端挂死或管道满时有界失败并安全回收 IRP
bool writeExactPipeOverlapped(
    HANDLE hPipe,
    const void* data,
    size_t len,
    HANDLE ioEvent,
    HANDLE stopEvent,
    DWORD timeoutMs,
    bool* outTimedOut = nullptr) noexcept {
    if (outTimedOut) {
        *outTimedOut = false;
    }
    if (hPipe == INVALID_HANDLE_VALUE || !ioEvent) {
        return false;
    }

    const auto* bytes = static_cast<const uint8_t*>(data);
    const auto deadline = std::chrono::steady_clock::now() + std::chrono::milliseconds(timeoutMs);
    size_t offset = 0;
    while (offset < len) {
        if (stopEvent && WaitForSingleObject(stopEvent, 0) == WAIT_OBJECT_0) {
            return false;
        }
        const DWORD chunk = static_cast<DWORD>((std::min<size_t>)(len - offset, 1u << 20));
        ResetEvent(ioEvent);
        OVERLAPPED ov{};
        ov.hEvent = ioEvent;
        DWORD written = 0;
        const BOOL ok = WriteFile(hPipe, bytes + offset, chunk, &written, &ov);
        if (ok) {
            if (written == 0 && !GetOverlappedResult(hPipe, &ov, &written, FALSE)) {
                return false;
            }
            if (written == 0) {
                return false;
            }
            offset += written;
            continue;
        }
        const DWORD err = GetLastError();
        if (err != ERROR_IO_PENDING) {
            return false;
        }

        const auto now = std::chrono::steady_clock::now();
        const DWORD remainingMs = (deadline > now)
            ? static_cast<DWORD>(std::chrono::duration_cast<std::chrono::milliseconds>(deadline - now).count())
            : 0u;

        HANDLE waitHandles[2] = { ioEvent, stopEvent };
        const DWORD waitCount = stopEvent ? 2u : 1u;
        const DWORD waitRes = WaitForMultipleObjects(waitCount, waitHandles, FALSE, remainingMs);
        if (waitRes == WAIT_OBJECT_0) {
            if (!GetOverlappedResult(hPipe, &ov, &written, FALSE) || written == 0) {
                return false;
            }
            offset += written;
            continue;
        }

        (void)CancelIoEx(hPipe, &ov);
        DWORD dummy = 0;
        (void)GetOverlappedResult(hPipe, &ov, &dummy, TRUE);
        if (waitRes == WAIT_TIMEOUT && outTimedOut) {
            *outTimedOut = true;
        }
        return false;
    }
    return true;
}

/// 支持即时停机唤醒的 OVERLAPPED 管道读：停机或切会话时 0ms 安全打断，无句柄关闭竞态
bool readExactPipeOverlapped(
    HANDLE hPipe,
    void* data,
    size_t len,
    HANDLE ioEvent,
    HANDLE stopEvent) noexcept {
    if (hPipe == INVALID_HANDLE_VALUE || !ioEvent) {
        return false;
    }
    auto* bytes = static_cast<uint8_t*>(data);
    size_t offset = 0;
    while (offset < len) {
        if (stopEvent && WaitForSingleObject(stopEvent, 0) == WAIT_OBJECT_0) {
            return false;
        }
        const DWORD chunk = static_cast<DWORD>((std::min<size_t>)(len - offset, 1u << 20));
        ResetEvent(ioEvent);
        OVERLAPPED ov{};
        ov.hEvent = ioEvent;
        DWORD got = 0;
        const BOOL ok = ReadFile(hPipe, bytes + offset, chunk, &got, &ov);
        if (ok) {
            if (got == 0 && !GetOverlappedResult(hPipe, &ov, &got, FALSE)) {
                return false;
            }
            if (got == 0) {
                return false;
            }
            offset += got;
            continue;
        }
        const DWORD err = GetLastError();
        if (err != ERROR_IO_PENDING) {
            return false;
        }

        HANDLE waitHandles[2] = { ioEvent, stopEvent };
        const DWORD waitCount = stopEvent ? 2u : 1u;
        const DWORD waitRes = WaitForMultipleObjects(waitCount, waitHandles, FALSE, INFINITE);
        if (waitRes == WAIT_OBJECT_0) {
            if (!GetOverlappedResult(hPipe, &ov, &got, FALSE) || got == 0) {
                return false;
            }
            offset += got;
            continue;
        }

        (void)CancelIoEx(hPipe, &ov);
        DWORD dummy = 0;
        (void)GetOverlappedResult(hPipe, &ov, &dummy, TRUE);
        return false;
    }
    return true;
}

/// 便携模式或自定义数据目录模式下将权威数据根目录写入当前进程环境 `TOOLS3000_DATA_ROOT`，
/// 确保 `CreateProcessWithTokenW(inheritCallerEnvironment=true)` 与 `CreateProcessW` 均精准透传给子进程。
void ensureChildDataRootEnvironment() noexcept {
    try {
        const DWORD existingLen = GetEnvironmentVariableW(L"TOOLS3000_DATA_ROOT", nullptr, 0);
        if (existingLen > 1) {
            std::vector<wchar_t> existingBuf(existingLen, L'\0');
            const DWORD copied = GetEnvironmentVariableW(
                L"TOOLS3000_DATA_ROOT", existingBuf.data(), existingLen);
            if (copied > 0 && copied < existingLen) {
                const std::filesystem::path existingPath(std::wstring(existingBuf.data(), copied));
                if (existingPath.is_absolute()) {
                    return;
                }
            }
        }
        if (!tools3000::core::WinUtils::isPortableMode() &&
            !tools3000::core::WinUtils::isUsingCustomDataDirectory()) {
            return;
        }
        const auto dataDir = tools3000::core::WinUtils::getAppDataDirectory();
        if (!dataDir.empty() && dataDir.is_absolute()) {
            (void)SetEnvironmentVariableW(L"TOOLS3000_DATA_ROOT", dataDir.c_str());
        }
    } catch (...) {
    }
}

std::wstring quoteCommandArg(const std::wstring& s) {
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

/// 宿主断连或会话清理时兜底解除热键暂停、原生录键态与鼠标/窗口管理录制静默态，防止设置窗异常关闭后输入钩子永久锁死。
void restoreHotkeysAfterUiHostDisconnect(bool allowSyncPauseReset) noexcept {
    try {
        tools3000::core::KeyboardHook::instance().setNativeCaptureActive(false);
        tools3000::core::MouseHook::instance().setPaused(false);
        tools3000::core::WindowKitController::instance().setRecordingMuted(false);
        if (tools3000::core::HotkeyManager::instance().isPaused()) {
            auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
            if (!allowSyncPauseReset && dispatcher.isInitialized()) {
                (void)dispatcher.post([]() {
                    tools3000::core::HotkeyManager::instance().setPaused(false);
                });
            } else {
                tools3000::core::HotkeyManager::instance().setPaused(false);
            }
        }
    } catch (...) {
    }
}

}  // namespace

std::wstring buildCurrentUserMediumIlPipeSddl(const std::wstring& userSid) {
    if (!isValidWindowsSidString(userSid)) {
        return std::wstring(kFallbackPipeSddl);
    }
    std::wstring sddl;
    sddl.reserve(userSid.size() + 64u);
    sddl += L"D:P(A;;GA;;;";
    sddl += userSid;
    sddl += L")(A;;GA;;;BA)(A;;GA;;;SY)S:(ML;;NW;;;ME)";
    return sddl;
}

std::wstring queryCurrentProcessUserSidString() noexcept {
    HANDLE rawToken = nullptr;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &rawToken) || !rawToken) {
        return {};
    }
    struct TokenGuard {
        HANDLE h = nullptr;
        ~TokenGuard() {
            if (h) CloseHandle(h);
        }
    } guard{rawToken};

    DWORD requiredBytes = 0;
    (void)GetTokenInformation(rawToken, TokenUser, nullptr, 0, &requiredBytes);
    if (requiredBytes < sizeof(TOKEN_USER) || requiredBytes > 64u * 1024u) {
        return {};
    }
    std::vector<uint8_t> buf(requiredBytes, 0);
    if (!GetTokenInformation(rawToken, TokenUser, buf.data(), requiredBytes, &requiredBytes)) {
        return {};
    }
    const auto* tokenUser = reinterpret_cast<const TOKEN_USER*>(buf.data());
    if (!tokenUser || !tokenUser->User.Sid) {
        return {};
    }
    LPWSTR rawSidStr = nullptr;
    if (!ConvertSidToStringSidW(tokenUser->User.Sid, &rawSidStr) || !rawSidStr) {
        return {};
    }
    std::wstring result(rawSidStr);
    LocalFree(rawSidStr);
    return result;
}

bool shouldGrantForegroundForHostCommand(std::string_view method) noexcept {
    return isInteractiveWindowRevealCommand(method) ||
           method == "open" ||
           method == "navigate" ||
           method == "preview" ||
           method == "quickAdd" ||
           method == "focus" ||
           method == "activate" ||
           method == "restore";
}

bool shouldGrantForegroundForHostCommandPayload(std::string_view method, const json& payload) noexcept {
    if (method == "show" && payload.is_object() && payload.value("preserveFocus", false)) {
        return false;
    }
    return shouldGrantForegroundForHostCommand(method);
}

bool shouldGrantForegroundForHostEvent(std::string_view method) noexcept {
    return method == "show" ||
           method == "toggle" ||
           method == "focus" ||
           method == "focusSearch" ||
           method == "activate" ||
           method == "open" ||
           method == "tools3000:setFolderScope";
}

NativeUiHostClient& NativeUiHostClient::gpuiInstance() {
    static NativeUiHostClient inst(kGpuiHostExeName, L"Tools3000_GpuiHost", "gpui_ui_host", true);
    return inst;
}

NativeUiHostClient& NativeUiHostClient::clipboardInstance() {
    static NativeUiHostClient inst(
        kGpuiHostExeName,
        L"Tools3000_GpuiClipHost",
        "gpui_clipboard_host",
        /*registerGlobalEventPusher=*/false,
        L"--role clipboard");
    return inst;
}

NativeUiHostClient::~NativeUiHostClient() {
    shutdown();
    if (m_writerStopEvent) {
        CloseHandle(m_writerStopEvent);
        m_writerStopEvent = nullptr;
    }
    if (m_readerStopEvent) {
        CloseHandle(m_readerStopEvent);
        m_readerStopEvent = nullptr;
    }
}

bool NativeUiHostClient::ensureIoEventsLocked() noexcept {
    if (!m_writerStopEvent) {
        m_writerStopEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    }
    if (!m_readerStopEvent) {
        m_readerStopEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    }
    if (!m_writerStopEvent || !m_readerStopEvent) {
        return false;
    }
    ResetEvent(m_writerStopEvent);
    ResetEvent(m_readerStopEvent);
    return true;
}

std::filesystem::path NativeUiHostClient::resolveHostExePath(const wchar_t* exeName) {
    const wchar_t* targetExe = (exeName && exeName[0] != L'\0') ? exeName : kGpuiHostExeName;
    const auto exeDir = tools3000::core::WinUtils::getExeDirectory();
    std::error_code ec;

    const auto besideExe = exeDir / targetExe;
    if (std::filesystem::is_regular_file(besideExe, ec)) {
        return besideExe;
    }

#if defined(_M_ARM64)
    constexpr const wchar_t* kTargetTriple = L"aarch64-pc-windows-msvc";
#else
    constexpr const wchar_t* kTargetTriple = L"x86_64-pc-windows-msvc";
#endif
    std::filesystem::path cur = exeDir;
    for (int depth = 0; depth < 6; ++depth) {
        const std::array<std::filesystem::path, 4> candidates = {
            cur / L"src" / L"ui_gpui" / L"target" / kTargetTriple / L"release" / targetExe,
            cur / L"src" / L"ui_gpui" / L"target" / L"release" / targetExe,
            cur / L"src" / L"ui_gpui" / L"target" / kTargetTriple / L"debug" / targetExe,
            cur / L"src" / L"ui_gpui" / L"target" / L"debug" / targetExe,
        };
        for (const auto& cand : candidates) {
            if (std::filesystem::is_regular_file(cand, ec)) {
                return cand;
            }
        }
        if (!cur.has_parent_path() || cur.parent_path() == cur) break;
        cur = cur.parent_path();
    }
    return {};
}

bool NativeUiHostClient::isGpuiHostAvailable() {
    return !resolveHostExePath(kGpuiHostExeName).empty();
}

bool NativeUiHostClient::isConnected() const noexcept {
    return m_connected.load(std::memory_order_acquire);
}

DWORD NativeUiHostClient::hostPid() const noexcept {
    return m_hostPid.load(std::memory_order_acquire);
}

void NativeUiHostClient::grantForegroundToHost() const noexcept {
    const DWORD pid = m_hostPid.load(std::memory_order_acquire);
    if (pid != 0) {
        if (!AllowSetForegroundWindow(pid)) {
            (void)AllowSetForegroundWindow(ASFW_ANY);
        }
    } else {
        (void)AllowSetForegroundWindow(ASFW_ANY);
    }
}

json NativeUiHostClient::lastHostInfo() const {
    std::lock_guard<std::mutex> lock(m_handshakeMutex);
    return m_lastHostInfo;
}

void NativeUiHostClient::setAutoRestartEnabled(bool enabled) noexcept {
    m_autoRestartEnabled.store(enabled, std::memory_order_release);
    if (!enabled) {
        m_recoveryCv.notify_all();
    }
}

bool NativeUiHostClient::ensureConnected(uint32_t timeoutMs) {
    if (tools3000::core::ProcessShutdownCoordinator::instance().isOsShutdownInProgress()) {
        return false;
    }
    if (m_connected.load(std::memory_order_acquire)) {
        return true;
    }
    std::lock_guard<std::mutex> lock(m_lifecycleMutex);
    if (tools3000::core::ProcessShutdownCoordinator::instance().isOsShutdownInProgress()) {
        return false;
    }
    if (m_connected.load(std::memory_order_acquire)) {
        return true;
    }
    m_shuttingDown.store(false, std::memory_order_release);
    m_gracefulIdleExit.store(false, std::memory_order_release);
    return startSessionLocked(timeoutMs);
}

bool NativeUiHostClient::startSessionLocked(uint32_t timeoutMs) {
    bool usedMediumIl = false;
    if (tryStartSessionOnceLocked(/*allowMediumIl=*/true, timeoutMs, usedMediumIl)) {
        return true;
    }
    if (shouldRetryInheritedAfterMediumIlHandshakeFailure(usedMediumIl, false)) {
        LOG_WARN(
            "NativeUiHostClient: medium-IL host handshake failed; retrying once with inherited CreateProcessW fallback");
        bool fallbackMedium = false;
        return tryStartSessionOnceLocked(/*allowMediumIl=*/false, timeoutMs, fallbackMedium);
    }
    return false;
}

bool NativeUiHostClient::tryStartSessionOnceLocked(bool allowMediumIl,
                                                   uint32_t timeoutMs,
                                                   bool& outUsedMediumIl) {
    outUsedMediumIl = false;
    stopSessionInternal(/*sendShutdownFrame=*/false);

    const auto hostExe = resolveHostExePath(m_exeName.c_str());
    if (hostExe.empty()) {
        LOG_WARN("NativeUiHostClient: native GPUI host executable not found");
        return false;
    }

    if (!ensureIoEventsLocked()) {
        LOG_ERROR("NativeUiHostClient: failed to initialize overlapped I/O events (err={})", GetLastError());
        return false;
    }

    const uint64_t sid = m_sessionSeq.fetch_add(1, std::memory_order_acq_rel) + 1;
    const DWORD selfPid = GetCurrentProcessId();
    const std::wstring pipePrefix =
        L"\\\\.\\pipe\\" + m_pipeTag + L"_" + std::to_wstring(selfPid) + L"_" + std::to_wstring(sid);
    const std::wstring pipeC2h = pipePrefix + L"_c2h";
    const std::wstring pipeH2c = pipePrefix + L"_h2c";

    ScopedSecurityDescriptor sec;
    LPSECURITY_ATTRIBUTES lpSa = sec.initCurrentUserMediumIl() ? &sec.sa : nullptr;

    // 建双单向 OVERLAPPED 命名管道：握手、写超时与停机取消全走内核事件异步驱动，
    // 彻底杜绝慢消费者或对端挂死时同步 WriteFile/ConnectNamedPipe 锁死主线程或停机死锁。
    HANDLE hC2h = CreateNamedPipeW(
        pipeC2h.c_str(),
        PIPE_ACCESS_OUTBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
        PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
        1,
        kPipeBufferBytes,
        0,
        timeoutMs,
        lpSa);
    if (hC2h == INVALID_HANDLE_VALUE) {
        LOG_ERROR("NativeUiHostClient: CreateNamedPipeW(c2h) failed (err={})", GetLastError());
        return false;
    }

    HANDLE hH2c = CreateNamedPipeW(
        pipeH2c.c_str(),
        PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
        PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
        1,
        0,
        kPipeBufferBytes,
        timeoutMs,
        lpSa);
    if (hH2c == INVALID_HANDLE_VALUE) {
        LOG_ERROR("NativeUiHostClient: CreateNamedPipeW(h2c) failed (err={})", GetLastError());
        CloseHandle(hC2h);
        return false;
    }

    // 创建 Job Object：确保父进程即便被任务管理器强杀，子进程也由内核瞬间清零
    HANDLE hJob = CreateJobObjectW(nullptr, nullptr);
    if (hJob) {
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION info{};
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if (!SetInformationJobObject(hJob, JobObjectExtendedLimitInformation, &info, sizeof(info))) {
            CloseHandle(hJob);
            hJob = nullptr;
        }
    }

    ensureChildDataRootEnvironment();

    const auto appDir = tools3000::core::WinUtils::getExeDirectory();
    std::wstring cmdLine = quoteCommandArg(hostExe.wstring()) +
                           L" --pipe " + quoteCommandArg(pipePrefix) +
                           L" --parent-pid " + std::to_wstring(selfPid) +
                           L" --app-dir " + quoteCommandArg(appDir.wstring());
    if (!m_extraArgs.empty()) {
        cmdLine += L" ";
        cmdLine += m_extraArgs;
    }

    // Least-Privilege UI / Privileged Core Split：
    // 管理员态父进程优先通过桌面 Shell 进程令牌以 Medium IL 拉起纯 UI 渲染宿主，
    // 彻底消除跨 UIPI 拖放拦截（保留 GPUI 原生 OLE 高亮与系统 '+' 光标），同时严禁设置 STARTF_USESHOWWINDOW | SW_HIDE；
    // 若极端无 explorer.exe 桌面环境或管道未能启用 Medium-IL 标签，自动平滑回退标准 CreateProcessW。
    PROCESS_INFORMATION pi{};
    BOOL spawnedFinal = FALSE;
    const char* launchIlLabel = "inherited";
    const bool parentElevated = tools3000::core::WinUtils::isCurrentProcessElevated();
    if (allowMediumIl && parentElevated && sec.mediumIlApplied) {
        DWORD unelevatedErr = ERROR_SUCCESS;
        if (tools3000::core::shell_launch_detail::tryCreateProcessUnelevatedViaShellToken(
                hostExe.wstring(),
                cmdLine,
                hostExe.parent_path().wstring(),
                CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB,
                pi,
                &unelevatedErr,
                /*inheritCallerEnvironment=*/true,
                /*requireSameUser=*/true)) {
            spawnedFinal = TRUE;
            launchIlLabel = "medium";
            outUsedMediumIl = true;
        } else {
            LOG_WARN(
                "NativeUiHostClient: medium-IL shell token launch unavailable (err={}); falling back to inherited CreateProcessW",
                unelevatedErr);
        }
    }

    if (!spawnedFinal) {
        // GUI 宿主子进程（windows_subsystem = "windows"）绝不设置 STARTF_USESHOWWINDOW + SW_HIDE：
        // 否则 Windows 会将该进程首个创建窗口的 SetWindowPlacement/ShowWindow(SW_SHOWNORMAL) 强制劫持为 SW_HIDE，
        // 导致设置中心首窗永久隐身（Vis=False）且后续点击任务栏/托盘完全无响应。
        STARTUPINFOW si{};
        si.cb = sizeof(si);
        ZeroMemory(&pi, sizeof(pi));

        std::vector<wchar_t> cmdBuf(cmdLine.begin(), cmdLine.end());
        cmdBuf.push_back(L'\0');

        spawnedFinal = CreateProcessW(
            hostExe.c_str(),
            cmdBuf.data(),
            nullptr,
            nullptr,
            FALSE,
            CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB,
            nullptr,
            hostExe.parent_path().c_str(),
            &si,
            &pi);
        if (!spawnedFinal) {
            // 某些嵌套 Job 环境禁用 CREATE_BREAKAWAY_FROM_JOB，自动降级为标准 CREATE_NO_WINDOW
            cmdBuf.assign(cmdLine.begin(), cmdLine.end());
            cmdBuf.push_back(L'\0');
            ZeroMemory(&pi, sizeof(pi));
            spawnedFinal = CreateProcessW(
                hostExe.c_str(),
                cmdBuf.data(),
                nullptr,
                nullptr,
                FALSE,
                CREATE_NO_WINDOW,
                nullptr,
                hostExe.parent_path().c_str(),
                &si,
                &pi);
        }
    }
    if (!spawnedFinal) {
        LOG_ERROR("NativeUiHostClient: CreateProcessW failed for {} (err={})",
                  tools3000::core::WinUtils::pathToUtf8(hostExe),
                  GetLastError());
        CloseHandle(hC2h);
        CloseHandle(hH2c);
        if (hJob) CloseHandle(hJob);
        return false;
    }

    if (hJob) {
        if (!AssignProcessToJobObject(hJob, pi.hProcess)) {
            LOG_WARN("NativeUiHostClient: AssignProcessToJobObject failed (pid={}, il={}, err={})",
                     pi.dwProcessId, launchIlLabel, GetLastError());
            CloseHandle(hJob);
            hJob = nullptr;
        }
    }
    CloseHandle(pi.hThread);

    // 全程使用 OVERLAPPED 管道握手：共享同一总截止时间并同时监听子进程早退事件，0 轮询、0 额外看门狗线程
    const auto startDeadline = std::chrono::steady_clock::now() +
                               std::chrono::milliseconds((std::max<uint32_t>)(timeoutMs, 100u));
    auto remainingConnectMs = [&startDeadline]() -> DWORD {
        const auto now = std::chrono::steady_clock::now();
        if (startDeadline <= now) {
            return 0u;
        }
        return static_cast<DWORD>(
            std::chrono::duration_cast<std::chrono::milliseconds>(startDeadline - now).count());
    };

    const bool c2hOk = connectNamedPipeOverlapped(hC2h, pi.hProcess, remainingConnectMs());
    const bool h2cOk = c2hOk && connectNamedPipeOverlapped(hH2c, pi.hProcess, remainingConnectMs());

    if (!c2hOk || !h2cOk) {
        LOG_ERROR("NativeUiHostClient: pipe handshake failed (c2h={}, h2c={}, pid={})",
                  c2hOk, h2cOk, pi.dwProcessId);
        TerminateProcess(pi.hProcess, 1);
        WaitForSingleObject(pi.hProcess, 1000);
        CloseHandle(pi.hProcess);
        CloseHandle(hC2h);
        CloseHandle(hH2c);
        if (hJob) CloseHandle(hJob);
        return false;
    }

    m_c2hPipe = hC2h;
    m_h2cPipe = hH2c;
    m_childProcess = pi.hProcess;
    m_jobObject = hJob;
    m_hostPid.store(pi.dwProcessId, std::memory_order_release);
    m_activeSessionId.store(sid, std::memory_order_release);

    {
        std::lock_guard<std::mutex> ql(m_outboundMutex);
        m_outboundQueue.clear();
        m_outboundClosed = false;
    }
    {
        std::lock_guard<std::mutex> hl(m_handshakeMutex);
        m_helloReceived = false;
    }

    m_writerThread = std::thread(&NativeUiHostClient::writerThreadLoop, this, m_c2hPipe, sid);
    m_readerThread = std::thread(&NativeUiHostClient::readerThreadLoop, this, m_h2cPipe, sid);

    // 等待子进程发送 hello 帧确认原生宿主事件循环已就绪（与管道握手共享同一总截止时间，杜绝翻倍阻塞主线程）
    bool ready = false;
    {
        std::unique_lock<std::mutex> hl(m_handshakeMutex);
        const auto nowSteady = std::chrono::steady_clock::now();
        const auto remainingMs = (startDeadline > nowSteady)
            ? std::chrono::duration_cast<std::chrono::milliseconds>(startDeadline - nowSteady)
            : std::chrono::milliseconds(150);
        (void)m_handshakeCv.wait_for(
            hl,
            (std::max)(remainingMs, std::chrono::milliseconds(150)),
            [this, sid]() {
                return m_helloReceived || m_activeSessionId.load(std::memory_order_acquire) != sid;
            });
        ready = m_helloReceived && m_activeSessionId.load(std::memory_order_acquire) == sid;
    }

    if (!ready) {
        LOG_ERROR("NativeUiHostClient: timed out waiting for UiHost hello handshake (pid={})", pi.dwProcessId);
        stopSessionInternal(/*sendShutdownFrame=*/false);
        return false;
    }

    m_connectedSinceTickMs.store(GetTickCount64(), std::memory_order_release);
    m_connected.store(true, std::memory_order_release);
    if (m_registerGlobalEventPusher && !m_eventPusherRegistered) {
        tools3000::core::MessageBridge::instance().registerEventPusher(
            m_eventPusherName,
            [this](const std::string& eventName, const json& data) {
                if (m_connected.load(std::memory_order_acquire)) {
                    (void)sendEvent("*", eventName, data);
                }
            });
        m_eventPusherRegistered = true;
    }

    LOG_INFO("NativeUiHostClient: connected to {} (pid={}, session={}, il={})",
             tools3000::core::WinUtils::wstringToUtf8(m_exeName), pi.dwProcessId, sid, launchIlLabel);

    // 通知所有已注册模块重推初始状态快照
    std::vector<ReadyCallback> readyCbs;
    json infoCopy = lastHostInfo();
    {
        std::lock_guard<std::mutex> ll(m_listenersMutex);
        for (const auto& kv : m_readyListeners) {
            readyCbs.push_back(kv.second);
        }
    }
    for (const auto& cb : readyCbs) {
        try {
            if (cb) cb(infoCopy);
        } catch (...) {
        }
    }
    return true;
}

void NativeUiHostClient::stopSessionInternal(bool sendShutdownFrame) {
    // 先将当前活跃会话 ID 清零，确保退场中的读写线程绝不再触发 onSessionDisconnected/重连死锁
    m_activeSessionId.store(0, std::memory_order_release);
    m_connected.store(false, std::memory_order_release);
    m_connectedSinceTickMs.store(0, std::memory_order_release);
    restoreHotkeysAfterUiHostDisconnect(/*allowSyncPauseReset=*/false);

    {
        std::lock_guard<std::mutex> ql(m_outboundMutex);
        m_outboundQueue.clear();
        if (sendShutdownFrame && m_c2hPipe != INVALID_HANDLE_VALUE) {
            json env = {
                {"kind", "shutdown"},
                {"id", 0},
                {"target", "host"},
                {"method", "shutdown"},
                {"payload", json::object()},
            };
            m_outboundQueue.push_back(OutboundItem{env.dump(), /*isControl=*/true, /*isShutdown=*/true});
        }
        m_outboundClosed = true;
    }
    m_outboundCv.notify_all();

    if (!sendShutdownFrame) {
        if (m_writerStopEvent) {
            SetEvent(m_writerStopEvent);
        }
        if (m_c2hPipe != INVALID_HANDLE_VALUE) {
            (void)CancelIoEx(m_c2hPipe, nullptr);
        }
    }

    // 立即通过事件唤醒读线程，保证 join 零阻塞、先 join 后关句柄杜绝句柄复用竞态
    if (m_readerStopEvent) {
        SetEvent(m_readerStopEvent);
    }
    if (m_h2cPipe != INVALID_HANDLE_VALUE) {
        (void)CancelIoEx(m_h2cPipe, nullptr);
    }

    if (m_writerThread.joinable() && m_writerThread.get_id() != std::this_thread::get_id()) {
        m_writerThread.join();
    }
    if (m_c2hPipe != INVALID_HANDLE_VALUE) {
        DisconnectNamedPipe(m_c2hPipe);
        CloseHandle(m_c2hPipe);
        m_c2hPipe = INVALID_HANDLE_VALUE;
    }

    if (m_childProcess) {
        const DWORD waitMs = sendShutdownFrame ? 1500u : 250u;
        if (WaitForSingleObject(m_childProcess, waitMs) == WAIT_TIMEOUT) {
            TerminateProcess(m_childProcess, 0);
            WaitForSingleObject(m_childProcess, 1000);
        }
        CloseHandle(m_childProcess);
        m_childProcess = nullptr;
    }
    if (m_jobObject) {
        CloseHandle(m_jobObject);
        m_jobObject = nullptr;
    }

    if (m_readerThread.joinable() && m_readerThread.get_id() != std::this_thread::get_id()) {
        m_readerThread.join();
    }
    if (m_h2cPipe != INVALID_HANDLE_VALUE) {
        DisconnectNamedPipe(m_h2cPipe);
        CloseHandle(m_h2cPipe);
        m_h2cPipe = INVALID_HANDLE_VALUE;
    }

    m_hostPid.store(0, std::memory_order_release);

    {
        std::lock_guard<std::mutex> hl(m_handshakeMutex);
    }
    m_handshakeCv.notify_all();
    {
        std::lock_guard<std::mutex> pl(m_pingMutex);
        for (auto& kv : m_pendingPings) {
            kv.second.done = true;
        }
    }
    m_pingCv.notify_all();
}

void NativeUiHostClient::shutdown() {
    m_shuttingDown.store(true, std::memory_order_release);
    m_recoveryCv.notify_all();
    {
        std::lock_guard<std::mutex> lock(m_lifecycleMutex);
        if (m_eventPusherRegistered) {
            tools3000::core::MessageBridge::instance().unregisterEventPusher(m_eventPusherName);
            m_eventPusherRegistered = false;
        }
        stopSessionInternal(/*sendShutdownFrame=*/true);
        {
            std::lock_guard<std::mutex> policyLock(m_hungRecoveryMutex);
            m_hungRecoveryPolicy.reset();
        }
    }
    m_recoveryThread.join();
}

bool NativeUiHostClient::enqueueOutboundJson(std::string jsonPayload, bool isControl, bool isShutdown) {
    if (jsonPayload.empty() || jsonPayload.size() > kMaxIpcFrameBytes) {
        return false;
    }
    {
        std::lock_guard<std::mutex> ql(m_outboundMutex);
        if (m_outboundClosed) return false;
        if (m_outboundQueue.size() >= kMaxOutboundQueue) {
            // 优先丢弃最老非关键事件帧，防止高频广播挤掉控制命令或关机帧，且主线程永远 0ms 阻塞
            auto it = std::find_if(m_outboundQueue.begin(), m_outboundQueue.end(), [](const OutboundItem& item) {
                return !item.isControl && !item.isShutdown;
            });
            if (it != m_outboundQueue.end()) {
                m_outboundQueue.erase(it);
            } else {
                m_outboundQueue.pop_front();
            }
        }
        m_outboundQueue.push_back(OutboundItem{std::move(jsonPayload), isControl, isShutdown});
    }
    m_outboundCv.notify_one();
    return true;
}

bool NativeUiHostClient::sendCommand(const std::string& target, const std::string& method, const json& payload) {
    if (m_connected.load(std::memory_order_acquire) && isInteractiveWindowRevealCommand(method)) {
        const uint64_t connectedSinceMs = m_connectedSinceTickMs.load(std::memory_order_acquire);
        const uint64_t nowMs = GetTickCount64();
        bool canProbe = false;
        {
            std::lock_guard<std::mutex> policyLock(m_hungRecoveryMutex);
            canProbe = m_hungRecoveryPolicy.canProbeNow(true, connectedSinceMs, nowMs) &&
                       m_hungRecoveryPolicy.shouldAttemptRecovery(nowMs);
        }
        if (canProbe) {
            const DWORD pid = hostPid();
            if (pid != 0 && probeProcessHasHungTopWindow(pid)) {
                bool recycled = false;
                {
                    std::lock_guard<std::mutex> lock(m_lifecycleMutex);
                    const DWORD currentPid = hostPid();
                    const uint64_t currentConnectedSinceMs =
                        m_connectedSinceTickMs.load(std::memory_order_acquire);
                    const uint64_t recycleNowMs = GetTickCount64();
                    bool shouldRecycle = false;
                    {
                        std::lock_guard<std::mutex> policyLock(m_hungRecoveryMutex);
                        shouldRecycle = m_connected.load(std::memory_order_acquire) &&
                                        currentPid == pid &&
                                        m_hungRecoveryPolicy.canProbeNow(
                                            true, currentConnectedSinceMs, recycleNowMs) &&
                                        m_hungRecoveryPolicy.shouldAttemptRecovery(recycleNowMs);
                        if (shouldRecycle) {
                            m_hungRecoveryPolicy.recordRecoveryAttempt(recycleNowMs);
                        }
                    }
                    if (shouldRecycle) {
                        LOG_WARN(
                            "NativeUiHostClient: detected hung UI host window (pid={}, target={}, method={}), recycling host process",
                            currentPid,
                            target,
                            method);
                        stopSessionInternal(/*sendShutdownFrame=*/false);
                        recycled = true;
                    }
                }
                if (recycled && !ensureConnected(4000)) {
                    return false;
                }
            }
        }
    }
    if (!m_connected.load(std::memory_order_acquire)) {
        if (!ensureConnected()) return false;
    }
    if (shouldGrantForegroundForHostCommandPayload(method, payload)) {
        grantForegroundToHost();
    }
    json env = {
        {"kind", "cmd"},
        {"id", 0},
        {"target", target},
        {"method", method},
        {"payload", payload},
    };
    return enqueueOutboundJson(env.dump(), /*isControl=*/true, /*isShutdown=*/false);
}

bool NativeUiHostClient::sendEvent(const std::string& target, const std::string& method, const json& payload) {
    if (!m_connected.load(std::memory_order_acquire)) {
        return false;
    }
    if (shouldGrantForegroundForHostEvent(method)) {
        grantForegroundToHost();
    }
    json env = {
        {"kind", "event"},
        {"id", 0},
        {"target", target},
        {"method", method},
        {"payload", payload},
    };
    return enqueueOutboundJson(env.dump(), /*isControl=*/false, /*isShutdown=*/false);
}

bool NativeUiHostClient::pingSync(uint32_t timeoutMs, json* outInfo) {
    if (!ensureConnected(timeoutMs)) {
        return false;
    }
    const uint64_t id = m_nextPingId.fetch_add(1, std::memory_order_acq_rel);
    {
        std::lock_guard<std::mutex> hl(m_handshakeMutex);
    }
    m_handshakeCv.notify_all();
    {
        std::lock_guard<std::mutex> pl(m_pingMutex);
        m_pendingPings[id] = PendingPing{};
    }
    json env = {
        {"kind", "ping"},
        {"id", id},
        {"target", "host"},
        {"method", "ping"},
        {"payload", json::object()},
    };
    if (!enqueueOutboundJson(env.dump(), /*isControl=*/true, /*isShutdown=*/false)) {
        std::lock_guard<std::mutex> pl(m_pingMutex);
        m_pendingPings.erase(id);
        return false;
    }

    std::unique_lock<std::mutex> pl(m_pingMutex);
    const bool ok = m_pingCv.wait_for(
        pl,
        std::chrono::milliseconds(timeoutMs),
        [this, id]() {
            auto it = m_pendingPings.find(id);
            return it == m_pendingPings.end() || it->second.done;
        });
    bool matched = false;
    auto it = m_pendingPings.find(id);
    if (it != m_pendingPings.end()) {
        if (ok && it->second.done && m_connected.load(std::memory_order_acquire)) {
            matched = true;
            if (outInfo) *outInfo = it->second.info;
        }
        m_pendingPings.erase(it);
    }
    return matched;
}

void NativeUiHostClient::registerTargetEventListener(const std::string& target, TargetEventCallback cb) {
    std::lock_guard<std::mutex> lock(m_listenersMutex);
    m_targetListeners[target] = std::move(cb);
}

void NativeUiHostClient::unregisterTargetEventListener(const std::string& target) {
    std::lock_guard<std::mutex> lock(m_listenersMutex);
    m_targetListeners.erase(target);
}

void NativeUiHostClient::registerReadyListener(const std::string& name, ReadyCallback cb) {
    std::lock_guard<std::mutex> lock(m_listenersMutex);
    m_readyListeners[name] = std::move(cb);
}

void NativeUiHostClient::unregisterReadyListener(const std::string& name) {
    std::lock_guard<std::mutex> lock(m_listenersMutex);
    m_readyListeners.erase(name);
}

void NativeUiHostClient::writerThreadLoop(HANDLE c2hPipe, uint64_t sessionId) {
    ScopedEventHandle writeEvent(CreateEventW(nullptr, TRUE, FALSE, nullptr));
    if (!writeEvent) {
        onSessionDisconnected(sessionId);
        return;
    }
    std::vector<uint8_t> frameBuf;
    frameBuf.reserve(4096);

    while (true) {
        OutboundItem item;
        {
            std::unique_lock<std::mutex> ql(m_outboundMutex);
            m_outboundCv.wait(ql, [this]() { return m_outboundClosed || !m_outboundQueue.empty(); });
            if (m_outboundQueue.empty()) {
                if (m_outboundClosed) break;
                continue;
            }
            item = std::move(m_outboundQueue.front());
            m_outboundQueue.pop_front();
        }

        // 将 4 字节长度头与正文合并为单次 OVERLAPPED 写入，减少系统调用并防止半帧错位
        const uint32_t len = static_cast<uint32_t>(item.payload.size());
        frameBuf.resize(sizeof(len) + item.payload.size());
        std::memcpy(frameBuf.data(), &len, sizeof(len));
        std::memcpy(frameBuf.data() + sizeof(len), item.payload.data(), item.payload.size());

        const DWORD timeoutMs = item.isShutdown ? kShutdownWriteTimeoutMs : kPipeWriteTimeoutMs;
        bool timedOut = false;
        if (!writeExactPipeOverlapped(
                c2hPipe,
                frameBuf.data(),
                frameBuf.size(),
                writeEvent.get(),
                m_writerStopEvent,
                timeoutMs,
                &timedOut)) {
            if (timedOut && !item.isShutdown) {
                LOG_WARN("NativeUiHostClient: outbound pipe write timed out after {}ms (session={}); triggering reconnect cleanup",
                         timeoutMs, sessionId);
            }
            if (!item.isShutdown) {
                onSessionDisconnected(sessionId);
            }
            break;
        }
    }
}

void NativeUiHostClient::readerThreadLoop(HANDLE h2cPipe, uint64_t sessionId) {
    ScopedEventHandle readEvent(CreateEventW(nullptr, TRUE, FALSE, nullptr));
    if (!readEvent) {
        onSessionDisconnected(sessionId);
        return;
    }
    while (true) {
        uint32_t len = 0;
        if (!readExactPipeOverlapped(h2cPipe, &len, sizeof(len), readEvent.get(), m_readerStopEvent)) {
            break;
        }
        if (len == 0 || len > kMaxIpcFrameBytes) {
            LOG_WARN("NativeUiHostClient: invalid frame length {} on session {}", len, sessionId);
            break;
        }
        std::string buf(len, '\0');
        if (!readExactPipeOverlapped(h2cPipe, buf.data(), len, readEvent.get(), m_readerStopEvent)) {
            break;
        }
        handleInboundMessage(buf, sessionId);
    }
    onSessionDisconnected(sessionId);
}

void NativeUiHostClient::handleInboundMessage(const std::string& rawJson, uint64_t /*sessionId*/) {
    json msg;
    try {
        msg = json::parse(rawJson);
    } catch (...) {
        return;
    }
    if (!msg.is_object()) return;

    const std::string kind = msg.value("kind", "");
    const uint64_t id = msg.value("id", static_cast<uint64_t>(0));
    const std::string target = msg.value("target", "");
    const std::string method = msg.value("method", "");
    const json payload = msg.contains("payload") ? msg["payload"] : json::object();

    if (kind == "hello") {
        {
            std::lock_guard<std::mutex> hl(m_handshakeMutex);
            m_lastHostInfo = payload;
            m_helloReceived = true;
        }
        m_handshakeCv.notify_all();
        return;
    }

    if (kind == "pong") {
        {
            std::lock_guard<std::mutex> hl(m_handshakeMutex);
            m_lastHostInfo = payload;
        }
        {
            std::lock_guard<std::mutex> pl(m_pingMutex);
            auto it = m_pendingPings.find(id);
            if (it != m_pendingPings.end()) {
                it->second.info = payload;
                it->second.done = true;
            }
        }
        m_pingCv.notify_all();
        return;
    }

    if (kind == "rpc") {
        dispatchRpcToMessageBridge(id, target, method, payload);
        return;
    }

    if (kind == "event") {
        if (target == "lifecycle" && method == "idleExit") {
            m_gracefulIdleExit.store(true, std::memory_order_release);
            LOG_INFO("NativeUiHostClient: host announced graceful idle exit (0 MB standby)");
            return;
        }
        TargetEventCallback cb;
        {
            std::lock_guard<std::mutex> ll(m_listenersMutex);
            auto it = m_targetListeners.find(target);
            if (it != m_targetListeners.end()) {
                cb = it->second;
            }
        }
        if (cb) {
            try {
                cb(method, payload);
            } catch (...) {
            }
        }
    }
}

void NativeUiHostClient::dispatchRpcToMessageBridge(
    uint64_t reqId,
    const std::string& target,
    const std::string& method,
    const json& params) {
    json req = {
        {"id", reqId},
        {"method", method},
        {"params", params.is_null() ? json::object() : params},
    };
    const std::string reqDump = req.dump();
    auto responder = [this, reqId, target, method](std::string responseJson) {
        if (!m_connected.load(std::memory_order_acquire)) return;
        json respPayload = json::object();
        try {
            json parsed = json::parse(responseJson);
            if (parsed.contains("result")) {
                respPayload = parsed["result"];
            } else if (parsed.contains("error")) {
                respPayload = json{{"ok", false}, {"error", parsed["error"]}};
            } else {
                respPayload = std::move(parsed);
            }
        } catch (...) {
            respPayload = json{{"ok", false}, {"error", "invalid_rpc_response"}};
        }
        json env = {
            {"kind", "rpc_resp"},
            {"id", reqId},
            {"target", target},
            {"method", method},
            {"payload", std::move(respPayload)},
        };
        (void)enqueueOutboundJson(env.dump(), /*isControl=*/true, /*isShutdown=*/false);
    };

    // 同步 Win32/UI 处理器假定在主线程执行（与历史 WebMessageReceived 语义 100% 一致）；
    // 异步处理器会被 handleMessageAsync 微秒级派发至后台线程池，绝不阻塞主线程。
    auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
    if (dispatcher.isInitialized()) {
        if (!dispatcher.post([reqDump, responder]() {
                tools3000::core::MessageBridge::instance().handleMessageAsync(reqDump, responder);
            })) {
            tools3000::core::MessageBridge::instance().handleMessageAsync(reqDump, responder);
        }
    } else {
        tools3000::core::MessageBridge::instance().handleMessageAsync(reqDump, responder);
    }
}

void NativeUiHostClient::onSessionDisconnected(uint64_t sessionId) {
    // 原子 CAS 保证同一会话在读写双线程同时失联时严格只触发一次清理，且停机清零后绝不重入恢复逻辑
    uint64_t expected = sessionId;
    if (sessionId == 0 || !m_activeSessionId.compare_exchange_strong(expected, 0, std::memory_order_acq_rel)) {
        return;
    }
    const bool wasConnected = m_connected.exchange(false, std::memory_order_acq_rel);
    m_connectedSinceTickMs.store(0, std::memory_order_release);
    {
        std::lock_guard<std::mutex> ql(m_outboundMutex);
        m_outboundClosed = true;
    }
    m_outboundCv.notify_all();
    if (m_writerStopEvent) {
        SetEvent(m_writerStopEvent);
    }
    if (m_readerStopEvent) {
        SetEvent(m_readerStopEvent);
    }
    {
        std::lock_guard<std::mutex> hl(m_handshakeMutex);
    }
    m_handshakeCv.notify_all();
    {
        std::lock_guard<std::mutex> pl(m_pingMutex);
        for (auto& kv : m_pendingPings) {
            kv.second.done = true;
        }
    }
    m_pingCv.notify_all();

    // 无论宿主正常空闲退场、写超时假死、意外崩溃还是关停，立即复位原生录键通道与暂停热键，杜绝热键永久锁死
    restoreHotkeysAfterUiHostDisconnect(/*allowSyncPauseReset=*/false);
    if (!wasConnected || m_shuttingDown.load(std::memory_order_acquire)) {
        return;
    }
    if (tools3000::core::ProcessShutdownCoordinator::instance().isOsShutdownInProgress()) {
        m_hostPid.store(0, std::memory_order_release);
        LOG_INFO("NativeUiHostClient: UI host disconnected during OS shutdown (session={}); suppressing crash recovery",
                 sessionId);
        return;
    }
    const bool gracefulIdle = m_gracefulIdleExit.exchange(false, std::memory_order_acq_rel);
    bool exitedZero = false;
    // 通过原子 PID 独立查询退出码，绝不无锁解引用 m_childProcess（杜绝与 stopSessionInternal CloseHandle 竞态）
    const DWORD hostPid = m_hostPid.load(std::memory_order_acquire);
    if (hostPid != 0) {
        HANDLE hQuery = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, hostPid);
        if (hQuery) {
            DWORD exitCode = STILL_ACTIVE;
            if (GetExitCodeProcess(hQuery, &exitCode) && exitCode == 0) {
                exitedZero = true;
            }
            CloseHandle(hQuery);
        }
    }
    if (gracefulIdle || exitedZero) {
        m_hostPid.store(0, std::memory_order_release);
        LOG_INFO("NativeUiHostClient: UI host exited cleanly for idle memory reclamation (session={}); will relaunch on demand",
                 sessionId);
        return;
    }
    LOG_WARN("NativeUiHostClient: Tools3000_GpuiHost.exe disconnected unexpectedly (session={}); core unaffected",
             sessionId);
    if (m_autoRestartEnabled.load(std::memory_order_acquire)) {
        scheduleCrashRecovery(sessionId);
    }
}

void NativeUiHostClient::scheduleCrashRecovery(uint64_t failedSessionId) {
    if (tools3000::core::ProcessShutdownCoordinator::instance().isOsShutdownInProgress() ||
        !m_autoRestartEnabled.load(std::memory_order_acquire)) {
        return;
    }
    const uint64_t nowMs = GetTickCount64();
    uint32_t backoffMs = 100u;
    {
        std::lock_guard<std::mutex> cw(m_crashWindowMutex);
        while (!m_recentCrashTicksMs.empty() && nowMs - m_recentCrashTicksMs.front() > kCrashWindowMs) {
            m_recentCrashTicksMs.pop_front();
        }
        if (m_recentCrashTicksMs.size() >= kMaxCrashesPerWindow) {
            LOG_ERROR("NativeUiHostClient: crash recovery throttled ({} restarts in {}ms)",
                      m_recentCrashTicksMs.size(), kCrashWindowMs);
            return;
        }
        m_recentCrashTicksMs.push_back(nowMs);
        backoffMs = 100u * static_cast<uint32_t>(1u << (m_recentCrashTicksMs.size() - 1));
    }

    {
        std::lock_guard<std::mutex> rl(m_recoveryMutex);
        if (m_shuttingDown.load(std::memory_order_acquire)) return;
        m_recoveryThread.startChained([this, failedSessionId, backoffMs]() {
            {
                std::unique_lock<std::mutex> wl(m_recoveryMutex);
                m_recoveryCv.wait_for(wl, std::chrono::milliseconds(backoffMs), [this]() {
                    return m_shuttingDown.load(std::memory_order_acquire) ||
                           !m_autoRestartEnabled.load(std::memory_order_acquire) ||
                           tools3000::core::ProcessShutdownCoordinator::instance().isOsShutdownInProgress();
                });
            }
            if (m_shuttingDown.load(std::memory_order_acquire) ||
                !m_autoRestartEnabled.load(std::memory_order_acquire) ||
                tools3000::core::ProcessShutdownCoordinator::instance().isOsShutdownInProgress()) {
                return;
            }
            if (failedSessionId != m_sessionSeq.load(std::memory_order_acquire)) return;
            std::lock_guard<std::mutex> lock(m_lifecycleMutex);
            if (m_shuttingDown.load(std::memory_order_acquire) ||
                m_connected.load(std::memory_order_acquire) ||
                !m_autoRestartEnabled.load(std::memory_order_acquire) ||
                tools3000::core::ProcessShutdownCoordinator::instance().isOsShutdownInProgress()) {
                return;
            }
            if (startSessionLocked(4000)) {
                LOG_INFO("NativeUiHostClient: crash self-heal succeeded after {}ms backoff", backoffMs);
            }
        });
    }
}

}  // namespace tools3000::ui
