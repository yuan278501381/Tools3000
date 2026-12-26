//! 搜索服务 `DEMAND_START` 生命周期硬守卫与 SCM 启动决策纯策略。
//!
//! 严格对照原 C++ `src/search/ServiceStartupPolicy.h` 与项目架构铁律：
//! - 主程序启动 (`AppStartup`)、隐藏 GPUI 预载 (`HiddenGpuiPreload`)、设置页轮询 (`SettingsPoll`)、
//!   窗口获焦 (`WindowFocus`)、主程序退出 (`AppShutdown`) 与无显式查询的窗口显示 (`WindowShown`)
//!   **绝不允许拉起搜索服务**；
//! - 仅当用户显式呼出搜索并输入需文件索引服务的非空查询、或用户显式点击手动同步文件夹/索引时，
//!   才允许经 `t3k_ipc::SearchPipeClient` 按需启动。

use serde::{Deserialize, Serialize};
use t3k_ipc::should_allow_auto_start;

use crate::constants::WIN32_ERROR_ACCESS_DENIED;
use crate::query_utils::{ViewportFilterOptions, should_bypass_file_service_for_viewport};

/// SCM 搜索服务观测状态。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScmServiceState {
    #[default]
    Missing,
    Stopped,
    StartPending,
    Running,
    StopPending,
    Failed,
}

/// 服务启动协调裁决。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartupAction {
    UseEndpoint,
    StartScmService,
    WaitForScmEndpoint,
    AllowPortableFallback,
    ReportUnavailable,
}

/// 搜索生命周期事件触发源。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchLifecycleTrigger {
    AppStartup,
    HiddenGpuiPreload,
    SettingsPoll,
    WindowFocus,
    AppShutdown,
    WindowShown,
    ExplicitUserQuery,
    ExplicitUserFolderSync,
    ExplicitServiceInstall,
    ExternalEverythingQuery,
}

/// `DEMAND_START` 守卫裁决结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DemandStartDecision {
    pub allow_start_service: bool,
    pub bypass_to_local_only: bool,
    pub reason: &'static str,
}

/// 纯函数判定搜索服务启动动作（对照 `ServiceStartupPolicy.h::decideStartupAction`）。
#[inline]
pub const fn decide_startup_action(
    endpoint_ready: bool,
    state: ScmServiceState,
    scm_start_explicitly_failed: bool,
) -> StartupAction {
    if endpoint_ready {
        return StartupAction::UseEndpoint;
    }
    match state {
        ScmServiceState::Missing => StartupAction::AllowPortableFallback,
        ScmServiceState::Stopped => {
            if scm_start_explicitly_failed {
                StartupAction::AllowPortableFallback
            } else {
                StartupAction::StartScmService
            }
        }
        ScmServiceState::StartPending | ScmServiceState::Running => {
            // SCM 服务正在运行但未暴露当前用户端点时，绝不拉起便携副本破坏单例
            StartupAction::WaitForScmEndpoint
        }
        ScmServiceState::StopPending | ScmServiceState::Failed => StartupAction::ReportUnavailable,
    }
}

/// `OpenService(SERVICE_START|QUERY)` 遇 `ERROR_ACCESS_DENIED` 时降级为只读查询。
#[inline]
pub const fn scm_open_should_retry_query_only(open_error: u32) -> bool {
    open_error == WIN32_ERROR_ACCESS_DENIED
}

/// SCM 运行中但等待超时仍无当前用户端点：判定为跨用户/凭据会话冲突，严禁盲目起便携实例。
#[inline]
pub const fn is_scm_endpoint_identity_conflict(
    state: ScmServiceState,
    endpoint_ready: bool,
    deadline_expired: bool,
) -> bool {
    deadline_expired && !endpoint_ready && matches!(state, ScmServiceState::Running)
}

/// 全链路 `DEMAND_START` 红线守卫：判断某触发源与查询上下文是否允许拉起搜索服务。
pub fn evaluate_demand_start_guard(
    trigger: SearchLifecycleTrigger,
    raw_query: &str,
    has_folder_scope: bool,
    viewport_filter: &ViewportFilterOptions,
    auto_start_enabled: bool,
) -> DemandStartDecision {
    match trigger {
        SearchLifecycleTrigger::AppStartup
        | SearchLifecycleTrigger::HiddenGpuiPreload
        | SearchLifecycleTrigger::SettingsPoll
        | SearchLifecycleTrigger::WindowFocus
        | SearchLifecycleTrigger::AppShutdown
        | SearchLifecycleTrigger::WindowShown => DemandStartDecision {
            allow_start_service: false,
            bypass_to_local_only: true,
            reason: "forbidden by DEMAND_START lifecycle invariant",
        },
        SearchLifecycleTrigger::ExplicitUserFolderSync
        | SearchLifecycleTrigger::ExplicitServiceInstall => DemandStartDecision {
            allow_start_service: true,
            bypass_to_local_only: false,
            reason: "explicit user sync or service install action",
        },
        SearchLifecycleTrigger::ExternalEverythingQuery => {
            let allowed = should_allow_auto_start(raw_query, true, auto_start_enabled);
            DemandStartDecision {
                allow_start_service: allowed,
                bypass_to_local_only: !allowed,
                reason: if allowed {
                    "explicit external Everything IPC query"
                } else {
                    "empty external query or auto_start disabled"
                },
            }
        }
        SearchLifecycleTrigger::ExplicitUserQuery => {
            if should_bypass_file_service_for_viewport(viewport_filter, raw_query, has_folder_scope)
            {
                return DemandStartDecision {
                    allow_start_service: false,
                    bypass_to_local_only: true,
                    reason: "both files and folders disabled without explicit file syntax",
                };
            }
            let allowed = should_allow_auto_start(raw_query, true, auto_start_enabled);
            DemandStartDecision {
                allow_start_service: allowed,
                bypass_to_local_only: !allowed,
                reason: if allowed {
                    "explicit user non-empty query eligible for on-demand service start"
                } else {
                    "blank query or auto_start disabled"
                },
            }
        }
    }
}
