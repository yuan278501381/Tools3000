#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// NativeUiHostClient.h — Tools3000_GpuiHost.exe 进程隔离原生 GPUI 宿主通信客户端
//
// 核心架构职责:
//   1. 惰性拉起并守护独立 GPUI 原生宿主进程 Tools3000_GpuiHost.exe；
//   2. 建立真全双工双单向受保护命名管道 (c2h 下行 + h2c 上行, 仅本用户/管理员/系统可访问, 拒绝远程客户端)；
//   3. 将 GPUI 进程发来的所有 JSON-RPC 无缝路由至 MessageBridge::handleMessageAsync（主线程零阻塞），
//      并将后端 EventBus/MessageBridge 事件广播至独立 GPUI 进程；
//   4. 进程级故障隔离：GPUI 进程极端崩溃时主进程核心热键/钩子/贴图/剪贴板 0 中断，100ms 退避自动拉起恢复。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_NATIVEUIHOSTCLIENT_H
#define TOOLS3000_UI_NATIVEUIHOSTCLIENT_H

#include <windows.h>
#include <atomic>
#include <condition_variable>
#include <cstdint>
#include <deque>
#include <filesystem>
#include <functional>
#include <mutex>
#include <string>
#include <string_view>
#include <thread>
#include <unordered_map>
#include <nlohmann/json.hpp>

#include "core/utils/ReapableThreadSlot.h"
#include "ui/HungHostRecoveryPolicy.h"

namespace tools3000::ui {

using json = nlohmann::json;

/// 命名管道安全回退 SDDL（当用户 SID 意外不可用时兜底，严格拒绝低权限异用户）
inline constexpr const wchar_t* kFallbackPipeSddl =
    L"D:P(A;;GA;;;OW)(A;;GA;;;BA)(A;;GA;;;SY)";

/// 纯函数：验证登录用户 SID 规范性并构造同用户 Medium-IL 命名管道 SDDL。
/// 合法 SID -> "D:P(A;;GA;;;<USER_SID>)(A;;GA;;;BA)(A;;GA;;;SY)S:(ML;;NW;;;ME)"
/// 空串或含非法/注入字符 -> 安全回退 kFallbackPipeSddl。
std::wstring buildCurrentUserMediumIlPipeSddl(const std::wstring& userSid);

/// 查询当前进程令牌对应的登录用户 SID 字符串（GetTokenInformation(TokenUser) + ConvertSidToStringSidW）。
std::wstring queryCurrentProcessUserSidString() noexcept;

/// 纯策略判定：向 GPUI 宿主发送该命令前是否需提前调用 AllowSetForegroundWindow(hostPid)。
bool shouldGrantForegroundForHostCommand(std::string_view method) noexcept;

/// 纯策略判定（含载荷感知）：无焦点呼出（如剪贴板 preserveFocus=true 的 show）绝不授权抢焦。
bool shouldGrantForegroundForHostCommandPayload(std::string_view method, const json& payload) noexcept;

/// 纯策略判定：向 GPUI 宿主推送该事件前是否需提前调用 AllowSetForegroundWindow(hostPid)。
bool shouldGrantForegroundForHostEvent(std::string_view method) noexcept;

/// 纯策略判定：当 Medium-IL 降权宿主握手失败时，是否应立即自动回退标准继承权限重启 (#466)。
inline constexpr bool shouldRetryInheritedAfterMediumIlHandshakeFailure(
    bool triedMediumIl,
    bool pipeHandshakeOk) noexcept {
    return triedMediumIl && !pipeHandshakeOk;
}

class NativeUiHostClient {
public:
    using TargetEventCallback = std::function<void(const std::string& method, const json& payload)>;
    using ReadyCallback = std::function<void(const json& hostInfo)>;

    static NativeUiHostClient& gpuiInstance();

    /// 独立剪贴板角色 Multi-Call 宿主单例（Tools3000_GpuiHost.exe --role clipboard，独立管道，不注册全局事件推送）
    static NativeUiHostClient& clipboardInstance();

    static std::filesystem::path resolveHostExePath(const wchar_t* exeName = L"Tools3000_GpuiHost.exe");
    static bool isGpuiHostAvailable();

    /// 惰性确保 Tools3000_GpuiHost.exe 已启动并完成双管道握手（线程安全）
    bool ensureConnected(uint32_t timeoutMs = 4000);

    /// 当前是否已连接且子进程存活
    bool isConnected() const noexcept;

    /// 当前托管的 UiHost 子进程 PID（未运行时为 0）
    DWORD hostPid() const noexcept;

    /// 跨进程前台激活权移交：通知 Windows 允许 UiHost 子进程调用 SetForegroundWindow，
    /// 彻底根治独立 UI 进程窗口（设置/搜索/托盘/超级面板）停在任务栏闪烁或无法获焦的问题
    void grantForegroundToHost() const noexcept;

    /// 获取最近一次 hello/pong 返回的引擎诊断信息
    json lastHostInfo() const;

    /// 向指定原生 UI 模块发送命令（如 target="tray", method="show"）
    bool sendCommand(const std::string& target, const std::string& method, const json& payload = json::object());

    /// 向指定原生 UI 模块或全局("*")推送事件
    bool sendEvent(const std::string& target, const std::string& method, const json& payload = json::object());

    /// 同步心跳探测（验证真全双工管道往返与 DLL 存活）
    bool pingSync(uint32_t timeoutMs = 2000, json* outInfo = nullptr);

    /// 注册/注销来自 UI 进程按 target 路由的上行事件回调
    void registerTargetEventListener(const std::string& target, TargetEventCallback cb);
    void unregisterTargetEventListener(const std::string& target);

    /// 注册/注销宿主就绪（首次连接或崩溃自愈重连后）回调
    void registerReadyListener(const std::string& name, ReadyCallback cb);
    void unregisterReadyListener(const std::string& name);

    /// 优雅关闭 UiHost 进程并回收双管道、线程与 Job Object（幂等）
    void shutdown();

    /// 测试辅助：配置是否允许自动崩溃重连（默认开启）
    void setAutoRestartEnabled(bool enabled) noexcept;

private:
    explicit NativeUiHostClient(std::wstring exeName = L"Tools3000_GpuiHost.exe",
                                std::wstring pipeTag = L"Tools3000_GpuiHost",
                                std::string eventPusherName = "gpui_ui_host",
                                bool registerGlobalEventPusher = true,
                                std::wstring extraArgs = {})
        : m_exeName(std::move(exeName)),
          m_pipeTag(std::move(pipeTag)),
          m_eventPusherName(std::move(eventPusherName)),
          m_registerGlobalEventPusher(registerGlobalEventPusher),
          m_extraArgs(std::move(extraArgs)) {}
    ~NativeUiHostClient();
    NativeUiHostClient(const NativeUiHostClient&) = delete;
    NativeUiHostClient& operator=(const NativeUiHostClient&) = delete;

    std::wstring m_exeName;
    std::wstring m_pipeTag;
    std::string m_eventPusherName;
    bool m_registerGlobalEventPusher = true;
    std::wstring m_extraArgs;

    struct OutboundItem {
        std::string payload;
        bool isControl = false;
        bool isShutdown = false;
    };

    static constexpr uint32_t kMaxIpcFrameBytes = 32u * 1024u * 1024u;
    static constexpr size_t kMaxOutboundQueue = 512u;
    static constexpr DWORD kPipeWriteTimeoutMs = 1500u;
    static constexpr DWORD kShutdownWriteTimeoutMs = 250u;

    bool ensureIoEventsLocked() noexcept;
    bool enqueueOutboundJson(std::string jsonPayload, bool isControl = false, bool isShutdown = false);
    bool startSessionLocked(uint32_t timeoutMs);
    bool tryStartSessionOnceLocked(bool allowMediumIl, uint32_t timeoutMs, bool& outUsedMediumIl);
    void stopSessionInternal(bool sendShutdownFrame);
    void writerThreadLoop(HANDLE c2hPipe, uint64_t sessionId);
    void readerThreadLoop(HANDLE h2cPipe, uint64_t sessionId);
    void handleInboundMessage(const std::string& rawJson, uint64_t sessionId);
    void dispatchRpcToMessageBridge(uint64_t reqId, const std::string& target,
                                    const std::string& method, const json& params);
    void onSessionDisconnected(uint64_t sessionId);
    void scheduleCrashRecovery(uint64_t failedSessionId);

    mutable std::mutex m_lifecycleMutex;
    std::atomic<bool> m_connected{false};
    std::atomic<bool> m_shuttingDown{false};
    std::atomic<bool> m_gracefulIdleExit{false};
    std::atomic<bool> m_autoRestartEnabled{true};
    std::atomic<uint64_t> m_sessionSeq{0};
    std::atomic<uint64_t> m_activeSessionId{0};
    std::atomic<DWORD> m_hostPid{0};
    std::atomic<uint64_t> m_connectedSinceTickMs{0};
    std::atomic<uint64_t> m_nextPingId{1};

    HANDLE m_c2hPipe = INVALID_HANDLE_VALUE;
    HANDLE m_h2cPipe = INVALID_HANDLE_VALUE;
    HANDLE m_writerStopEvent = nullptr;
    HANDLE m_readerStopEvent = nullptr;
    HANDLE m_childProcess = nullptr;
    HANDLE m_jobObject = nullptr;

    std::thread m_writerThread;
    std::thread m_readerThread;
    std::mutex m_recoveryMutex;
    std::condition_variable m_recoveryCv;
    tools3000::core::ReapableThreadSlot m_recoveryThread;
    bool m_eventPusherRegistered = false;

    std::mutex m_outboundMutex;
    std::condition_variable m_outboundCv;
    std::deque<OutboundItem> m_outboundQueue;
    bool m_outboundClosed = false;

    mutable std::mutex m_handshakeMutex;
    std::condition_variable m_handshakeCv;
    bool m_helloReceived = false;
    json m_lastHostInfo = json::object();

    struct PendingPing {
        bool done = false;
        json info = json::object();
    };
    std::mutex m_pingMutex;
    std::condition_variable m_pingCv;
    std::unordered_map<uint64_t, PendingPing> m_pendingPings;

    mutable std::mutex m_listenersMutex;
    std::unordered_map<std::string, TargetEventCallback> m_targetListeners;
    std::unordered_map<std::string, ReadyCallback> m_readyListeners;

    std::mutex m_crashWindowMutex;
    std::deque<uint64_t> m_recentCrashTicksMs;

    std::mutex m_hungRecoveryMutex;
    HungHostRecoveryPolicy m_hungRecoveryPolicy;
};

}  // namespace tools3000::ui

#endif  // TOOLS3000_UI_NATIVEUIHOSTCLIENT_H
