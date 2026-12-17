// ─────────────────────────────────────────────────────────────────────────────
// NativeUiHostClient.cpp — Tools3000_GpuiHost.exe 双管道真全双工宿主通信实现
// ─────────────────────────────────────────────────────────────────────────────

#include "ui/NativeUiHostClient.h"
#include "ui/UiEnginePolicy.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/ipc/MessageBridge.h"
#include "core/logger/Logger.h"
#include "core/utils/WinUtils.h"

#include <sddl.h>
#include <array>
#include <chrono>
#include <vector>

namespace tools3000::ui {

namespace {

constexpr DWORD kPipeBufferBytes = 256u * 1024u;
constexpr uint64_t kCrashWindowMs = 10'000u;
constexpr size_t kMaxCrashesPerWindow = 5u;

struct ScopedSecurityDescriptor {
    PSECURITY_DESCRIPTOR sd = nullptr;
    SECURITY_ATTRIBUTES sa{};

    bool initCurrentUserOnly() {
        // 仅允许管道所有者、本机管理员组与 SYSTEM 访问，阻断同机其他低权限用户探测
        if (!ConvertStringSecurityDescriptorToSecurityDescriptorW(
                L"D:P(A;;GA;;;OW)(A;;GA;;;BA)(A;;GA;;;SY)",
                SDDL_REVISION_1,
                &sd,
                nullptr)) {
            return false;
        }
        sa.nLength = sizeof(SECURITY_ATTRIBUTES);
        sa.lpSecurityDescriptor = sd;
        sa.bInheritHandle = FALSE;
        return true;
    }

    ~ScopedSecurityDescriptor() {
        if (sd) {
            LocalFree(sd);
            sd = nullptr;
        }
    }
};

bool writeExactPipe(HANDLE hPipe, const void* data, size_t len) noexcept {
    const auto* bytes = static_cast<const uint8_t*>(data);
    size_t offset = 0;
    while (offset < len) {
        const DWORD chunk = static_cast<DWORD>(std::min<size_t>(len - offset, 1u << 20));
        DWORD written = 0;
        if (!WriteFile(hPipe, bytes + offset, chunk, &written, nullptr) || written == 0) {
            return false;
        }
        offset += written;
    }
    return true;
}

bool readExactPipe(HANDLE hPipe, void* data, size_t len) noexcept {
    auto* bytes = static_cast<uint8_t*>(data);
    size_t offset = 0;
    while (offset < len) {
        const DWORD chunk = static_cast<DWORD>(std::min<size_t>(len - offset, 1u << 20));
        DWORD got = 0;
        if (!ReadFile(hPipe, bytes + offset, chunk, &got, nullptr) || got == 0) {
            return false;
        }
        offset += got;
    }
    return true;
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

/// 宿主断连或会话清理时兜底解除热键暂停与原生录键态，防止设置窗异常关闭后全系统热键永久锁死。
void restoreHotkeysAfterUiHostDisconnect(bool allowSyncPauseReset) noexcept {
    try {
        tools3000::core::KeyboardHook::instance().setNativeCaptureActive(false);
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

NativeUiHostClient& NativeUiHostClient::gpuiInstance() {
    static NativeUiHostClient inst(kGpuiHostExeName, L"Tools3000_GpuiHost", "gpui_ui_host", true);
    return inst;
}

NativeUiHostClient::~NativeUiHostClient() {
    shutdown();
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
}

bool NativeUiHostClient::ensureConnected(uint32_t timeoutMs) {
    if (m_connected.load(std::memory_order_acquire)) {
        return true;
    }
    std::lock_guard<std::mutex> lock(m_lifecycleMutex);
    if (m_connected.load(std::memory_order_acquire)) {
        return true;
    }
    m_shuttingDown.store(false, std::memory_order_release);
    m_gracefulIdleExit.store(false, std::memory_order_release);
    return startSessionLocked(timeoutMs);
}

bool NativeUiHostClient::startSessionLocked(uint32_t timeoutMs) {
    stopSessionInternal(/*sendShutdownFrame=*/false);

    const auto hostExe = resolveHostExePath(m_exeName.c_str());
    if (hostExe.empty()) {
        LOG_WARN("NativeUiHostClient: native GPUI host executable not found");
        return false;
    }

    const uint64_t sid = m_sessionId.fetch_add(1, std::memory_order_acq_rel) + 1;
    const DWORD selfPid = GetCurrentProcessId();
    const std::wstring pipePrefix =
        L"\\\\.\\pipe\\" + m_pipeTag + L"_" + std::to_wstring(selfPid) + L"_" + std::to_wstring(sid);
    const std::wstring pipeC2h = pipePrefix + L"_c2h";
    const std::wstring pipeH2c = pipePrefix + L"_h2c";

    ScopedSecurityDescriptor sec;
    LPSECURITY_ATTRIBUTES lpSa = sec.initCurrentUserOnly() ? &sec.sa : nullptr;

    // 建双单向命名管道（建连接阶段用 OVERLAPPED 便于超时取消，读写线程里走干净的同步流或独立句柄）
    // 注意：Windows 上用 FILE_FLAG_OVERLAPPED 创建的管道句柄必须带 OVERLAPPED 读写，
    // 因此我们只在 ConnectNamedPipe 阶段使用普通同步模式配合极快连接线程或直接标准模式：
    // 为保证 ReadFile/WriteFile 100% 简洁无错，这里用标准同步管道 + 先拉起子进程再 ConnectNamedPipe，
    // 若子进程提前退场则通过监控线程调用 CancelSynchronousIo 立即解阻！
    HANDLE hC2h = CreateNamedPipeW(
        pipeC2h.c_str(),
        PIPE_ACCESS_OUTBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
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
        PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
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

    const auto appDir = tools3000::core::WinUtils::getExeDirectory();
    std::wstring cmdLine = quoteCommandArg(hostExe.wstring()) +
                           L" --pipe " + quoteCommandArg(pipePrefix) +
                           L" --parent-pid " + std::to_wstring(selfPid) +
                           L" --app-dir " + quoteCommandArg(appDir.wstring());

    // GUI 宿主子进程（windows_subsystem = "windows"）绝不设置 STARTF_USESHOWWINDOW + SW_HIDE：
    // 否则 Windows 会将该进程首个创建窗口的 SetWindowPlacement/ShowWindow(SW_SHOWNORMAL) 强制劫持为 SW_HIDE，
    // 导致设置中心首窗永久隐身（Vis=False）且后续点击任务栏/托盘完全无响应。
    STARTUPINFOW si{};
    si.cb = sizeof(si);
    PROCESS_INFORMATION pi{};

    std::vector<wchar_t> cmdBuf(cmdLine.begin(), cmdLine.end());
    cmdBuf.push_back(L'\0');

    const BOOL spawned = CreateProcessW(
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
    BOOL spawnedFinal = spawned;
    if (!spawnedFinal) {
        // 某些嵌套 Job 环境禁用 CREATE_BREAKAWAY_FROM_JOB，自动降级为标准 CREATE_NO_WINDOW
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
            CloseHandle(hJob);
            hJob = nullptr;
        }
    }
    CloseHandle(pi.hThread);

    // 异步超时守护线程：采用内核事件 WaitForMultipleObjects 零轮询守卫，
    // 管道一连上 SetEvent 0ms 立即唤醒结束，彻底消除原 40ms 轮询阻塞冷启延时；
    // 若子进程异常早退或连接超时，用 CancelSynchronousIo 立即解阻 ConnectNamedPipe。
    const auto startDeadline = std::chrono::steady_clock::now() +
                               std::chrono::milliseconds((std::max<uint32_t>)(timeoutMs, 100u));
    std::atomic<bool> connectDone{false};
    HANDLE connectDoneEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    HANDLE mainThreadDup = nullptr;
    DuplicateHandle(
        GetCurrentProcess(),
        GetCurrentThread(),
        GetCurrentProcess(),
        &mainThreadDup,
        THREAD_ALL_ACCESS,
        FALSE,
        0);
    std::thread guardThread([proc = pi.hProcess, mainThreadDup, connectDoneEvent, timeoutMs, &connectDone]() {
        HANDLE waitHandles[2] = { proc, connectDoneEvent };
        const DWORD waitCount = connectDoneEvent ? 2u : 1u;
        const DWORD waitRes = WaitForMultipleObjects(waitCount, waitHandles, FALSE, timeoutMs);
        if (waitRes != WAIT_OBJECT_0 + 1 && !connectDone.load(std::memory_order_acquire) && mainThreadDup) {
            CancelSynchronousIo(mainThreadDup);
        }
    });

    auto connectOne = [](HANDLE p) -> bool {
        if (ConnectNamedPipe(p, nullptr)) return true;
        return GetLastError() == ERROR_PIPE_CONNECTED;
    };

    const bool c2hOk = connectOne(hC2h);
    const bool h2cOk = c2hOk && connectOne(hH2c);
    connectDone.store(true, std::memory_order_release);
    if (connectDoneEvent) SetEvent(connectDoneEvent);
    if (guardThread.joinable()) guardThread.join();
    if (connectDoneEvent) CloseHandle(connectDoneEvent);
    if (mainThreadDup) CloseHandle(mainThreadDup);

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
        ready = m_handshakeCv.wait_for(
            hl,
            (std::max)(remainingMs, std::chrono::milliseconds(150)),
            [this]() { return m_helloReceived; });
    }

    if (!ready) {
        LOG_ERROR("NativeUiHostClient: timed out waiting for UiHost hello handshake (pid={})", pi.dwProcessId);
        stopSessionInternal(/*sendShutdownFrame=*/false);
        return false;
    }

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

    LOG_INFO("NativeUiHostClient: connected to {} (pid={}, session={})",
             tools3000::core::WinUtils::wstringToUtf8(m_exeName), pi.dwProcessId, sid);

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
    m_connected.store(false, std::memory_order_release);
    restoreHotkeysAfterUiHostDisconnect(/*allowSyncPauseReset=*/false);

    if (sendShutdownFrame && m_c2hPipe != INVALID_HANDLE_VALUE) {
        json env = {
            {"kind", "shutdown"},
            {"id", 0},
            {"target", "host"},
            {"method", "shutdown"},
            {"payload", json::object()},
        };
        (void)enqueueOutboundJson(env.dump());
    }

    {
        std::lock_guard<std::mutex> ql(m_outboundMutex);
        m_outboundClosed = true;
    }
    m_outboundCv.notify_all();

    if (m_h2cPipe != INVALID_HANDLE_VALUE) {
        CancelIoEx(m_h2cPipe, nullptr);
        DisconnectNamedPipe(m_h2cPipe);
    }
    if (m_c2hPipe != INVALID_HANDLE_VALUE && !sendShutdownFrame) {
        CancelIoEx(m_c2hPipe, nullptr);
        DisconnectNamedPipe(m_c2hPipe);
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

    if (m_h2cPipe != INVALID_HANDLE_VALUE) {
        CloseHandle(m_h2cPipe);
        m_h2cPipe = INVALID_HANDLE_VALUE;
    }
    if (m_readerThread.joinable() && m_readerThread.get_id() != std::this_thread::get_id()) {
        m_readerThread.join();
    }

    m_hostPid.store(0, std::memory_order_release);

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
    std::thread recoveryToJoin;
    {
        std::lock_guard<std::mutex> lock(m_lifecycleMutex);
        if (m_eventPusherRegistered) {
            tools3000::core::MessageBridge::instance().unregisterEventPusher(m_eventPusherName);
            m_eventPusherRegistered = false;
        }
        {
            std::lock_guard<std::mutex> rl(m_recoveryMutex);
            if (m_recoveryThread.joinable()) {
                recoveryToJoin = std::move(m_recoveryThread);
            }
        }
        stopSessionInternal(/*sendShutdownFrame=*/true);
    }
    if (recoveryToJoin.joinable() && recoveryToJoin.get_id() != std::this_thread::get_id()) {
        recoveryToJoin.join();
    }
}

bool NativeUiHostClient::enqueueOutboundJson(std::string jsonPayload) {
    if (jsonPayload.empty() || jsonPayload.size() > kMaxIpcFrameBytes) {
        return false;
    }
    {
        std::lock_guard<std::mutex> ql(m_outboundMutex);
        if (m_outboundClosed) return false;
        if (m_outboundQueue.size() >= kMaxOutboundQueue) {
            // 丢弃最老非关键帧，严防慢消费者导致内存膨胀
            m_outboundQueue.pop_front();
        }
        m_outboundQueue.push_back(std::move(jsonPayload));
    }
    m_outboundCv.notify_one();
    return true;
}

bool NativeUiHostClient::sendCommand(const std::string& target, const std::string& method, const json& payload) {
    if (!m_connected.load(std::memory_order_acquire)) {
        if (!ensureConnected()) return false;
    }
    if (method == "show" || method == "focusSearch" || method == "toggle") {
        grantForegroundToHost();
    }
    json env = {
        {"kind", "cmd"},
        {"id", 0},
        {"target", target},
        {"method", method},
        {"payload", payload},
    };
    return enqueueOutboundJson(env.dump());
}

bool NativeUiHostClient::sendEvent(const std::string& target, const std::string& method, const json& payload) {
    if (!m_connected.load(std::memory_order_acquire)) {
        return false;
    }
    json env = {
        {"kind", "event"},
        {"id", 0},
        {"target", target},
        {"method", method},
        {"payload", payload},
    };
    return enqueueOutboundJson(env.dump());
}

bool NativeUiHostClient::pingSync(uint32_t timeoutMs, json* outInfo) {
    if (!ensureConnected(timeoutMs)) {
        return false;
    }
    const uint64_t id = m_nextPingId.fetch_add(1, std::memory_order_acq_rel);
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
    if (!enqueueOutboundJson(env.dump())) {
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
    while (true) {
        std::string payload;
        {
            std::unique_lock<std::mutex> ql(m_outboundMutex);
            m_outboundCv.wait(ql, [this]() { return m_outboundClosed || !m_outboundQueue.empty(); });
            if (m_outboundQueue.empty()) {
                if (m_outboundClosed) break;
                continue;
            }
            payload = std::move(m_outboundQueue.front());
            m_outboundQueue.pop_front();
        }
        const uint32_t len = static_cast<uint32_t>(payload.size());
        if (!writeExactPipe(c2hPipe, &len, sizeof(len)) ||
            !writeExactPipe(c2hPipe, payload.data(), payload.size())) {
            onSessionDisconnected(sessionId);
            break;
        }
    }
}

void NativeUiHostClient::readerThreadLoop(HANDLE h2cPipe, uint64_t sessionId) {
    while (true) {
        uint32_t len = 0;
        if (!readExactPipe(h2cPipe, &len, sizeof(len))) {
            break;
        }
        if (len == 0 || len > kMaxIpcFrameBytes) {
            LOG_WARN("NativeUiHostClient: invalid frame length {} on session {}", len, sessionId);
            break;
        }
        std::string buf(len, '\0');
        if (!readExactPipe(h2cPipe, buf.data(), len)) {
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
        (void)enqueueOutboundJson(env.dump());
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
    if (sessionId != m_sessionId.load(std::memory_order_acquire)) {
        return;
    }
    const bool wasConnected = m_connected.exchange(false, std::memory_order_acq_rel);
    // 无论宿主正常空闲退场、意外崩溃还是关停，立即复位原生录键通道与暂停热键，杜绝热键永久锁死
    restoreHotkeysAfterUiHostDisconnect(/*allowSyncPauseReset=*/false);
    if (!wasConnected || m_shuttingDown.load(std::memory_order_acquire)) {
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

    std::thread prevRecovery;
    {
        std::lock_guard<std::mutex> rl(m_recoveryMutex);
        if (m_shuttingDown.load(std::memory_order_acquire)) return;
        if (m_recoveryThread.joinable()) {
            prevRecovery = std::move(m_recoveryThread);
        }
        m_recoveryThread = std::thread([this, failedSessionId, backoffMs]() {
            {
                std::unique_lock<std::mutex> wl(m_recoveryMutex);
                m_recoveryCv.wait_for(wl, std::chrono::milliseconds(backoffMs), [this]() {
                    return m_shuttingDown.load(std::memory_order_acquire);
                });
            }
            if (m_shuttingDown.load(std::memory_order_acquire)) return;
            if (failedSessionId != m_sessionId.load(std::memory_order_acquire)) return;
            std::lock_guard<std::mutex> lock(m_lifecycleMutex);
            if (m_shuttingDown.load(std::memory_order_acquire) || m_connected.load(std::memory_order_acquire)) {
                return;
            }
            if (startSessionLocked(4000)) {
                LOG_INFO("NativeUiHostClient: crash self-heal succeeded after {}ms backoff", backoffMs);
            }
        });
    }
    if (prevRecovery.joinable() && prevRecovery.get_id() != std::this_thread::get_id()) {
        prevRecovery.join();
    }
}

}  // namespace tools3000::ui
