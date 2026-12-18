#pragma once

#include <windows.h>

// 搜索服务启动判定保持纯函数：SCM 的状态与客户端是否已连接到本用户端点
// 被分离，单元测试不依赖真实服务、磁盘或管理员权限。

namespace tools3000::search {

enum class ScmServiceState {
    Missing,
    Stopped,
    StartPending,
    Running,
    StopPending,
    Failed,
};

enum class StartupAction {
    UseEndpoint,
    StartScmService,
    WaitForScmEndpoint,
    AllowPortableFallback,
    ReportUnavailable,
};

inline StartupAction decideStartupAction(
    bool endpointReady, ScmServiceState state, bool scmStartExplicitlyFailed) noexcept {
    if (endpointReady) return StartupAction::UseEndpoint;
    switch (state) {
        case ScmServiceState::Missing:
            return StartupAction::AllowPortableFallback;
        case ScmServiceState::Stopped:
            return scmStartExplicitlyFailed ? StartupAction::AllowPortableFallback
                                             : StartupAction::StartScmService;
        case ScmServiceState::StartPending:
        case ScmServiceState::Running:
            // A running SCM instance without this endpoint is not evidence that
            // starting a portable instance is safe. Keep the singleton intact.
            return StartupAction::WaitForScmEndpoint;
        case ScmServiceState::StopPending:
        case ScmServiceState::Failed:
            return StartupAction::ReportUnavailable;
    }
    return StartupAction::ReportUnavailable;
}

/// OpenService(SERVICE_START|QUERY) 常因普通用户没有启动权限而 ACCESS_DENIED，
/// 并不表示服务不存在。此时应降级为只查询；查不到或服务已停止则走便携进程。
inline bool scmOpenShouldRetryQueryOnly(DWORD openError) noexcept {
    return openError == ERROR_ACCESS_DENIED;
}

/// Once a SCM service is RUNNING it must publish the authenticated per-user
/// endpoint promptly. Reaching the bounded wait deadline without that endpoint
/// means its launch credentials belong to another interactive user/session (or
/// are stale), not that portable fallback is safe.
inline bool isScmEndpointIdentityConflict(
    ScmServiceState state, bool endpointReady, bool deadlineExpired) noexcept {
    return deadlineExpired && !endpointReady && state == ScmServiceState::Running;
}

/// 本机 Everything IPC 可用时，是否应跳过 SCM 直接拉起便携搜索进程。
///
/// 理由：Everything 模式下服务不需要 SYSTEM 权限（不再读 MFT/USN），而便携进程与
/// Everything 同处用户会话，可以直连 IPC；SCM 服务在会话 0，探测不到 Everything 的 IPC 窗口，
/// 只能用自研索引。
/// 只有 SCM 服务**当前没有运行**时才允许——它一旦在跑，就仍是唯一单例，必须继续等待它
/// 发布本用户端点；两者共用 `Global\Tools3000_Service_Instance` 单例互斥量，后启动者会直接退出。
inline bool shouldPreferPortableForEverything(
    bool everythingIpcReady, bool scmServiceRunning) noexcept {
    return everythingIpcReady && !scmServiceRunning;
}

}  // namespace tools3000::search
