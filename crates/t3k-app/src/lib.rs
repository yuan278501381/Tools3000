//! `t3k-app` — Tools3000 方案 A+ 域 1 极稳常驻内核主宿主库。
//!
//! 架构分层：
//! - `constants`：全域不可变工程常量（关机层级 `0x280`/`0x300`、定时器 `0x455C`、重型 DLL 红线）；
//! - `cli`：主宿主命令行参数解析与 `RuntimeNamespace` 沙箱融合；
//! - `single_instance`：`Local\` 会话级单实例互斥锁（支持 WinServer 多并发 RDP）与跨实例消息转发；
//! - `shutdown`：`0x280` 两阶段 OS 关机协议与 `<300ms` 快车道控制器；
//! - `supervisor`（别名 `host_supervisor`）：5 隔离域全惰性监督、`HungHostRecoveryPolicy` 假死探活自愈与前景授权移交；
//! - `message_loop`（别名 `message_window`）：Win32 隐藏宿主消息窗、`KeyboardPipeline` 与电源/会话/DPI/热键自愈泵；
//! - `composition`：OCP 组合根（注册全部 20 个业务模块 + 10 组宿主核心 RPC 路由 + 未来扩展槽）；
//! - `rpc_domains`：400/400 RPC 对账补齐与 R3 合规/审批/拖拽路由总装；
//! - `compliance_guard`：3 层 GPO 策略覆盖链、断网模式、Bit 13 密码框脱钩与 UIPI 节流；
//! - `managed_registry`：三类受管子进程注册表（按需常驻、短命 Job Object Worker、提权继任）；
//! - `pin_session_ssot`：P1 持有的贴图 BGRA SHM 句柄、置顶与托盘最小化外部窗口恢复兜底；
//! - `runtime_wiring`：`P1RuntimeCoordinator` 运行期接线中枢；
//! - `cli_probe`：`--probe-startup` 极速无副作用自检与 PE 静态导入表 0 重型 DLL 实锤校验。

pub mod audio_bridge;
pub mod autostart_manager;
pub mod builtin_commands_wiring;
pub mod cli;
pub mod cli_probe;
pub mod clipboard_ui_bridge;
pub mod clipboard_win32;
pub mod clipboard_win32_focus;
pub mod compliance_guard;
pub mod composition;
pub mod constants;
pub mod dialog_win32_host;
pub mod elevation;
pub mod gesture_runtime;
pub mod http_client;
pub mod input_exec;
pub mod keycast_bridge;
pub mod managed_registry;
pub mod message_loop;
pub mod opencc;
pub mod overlay_translate_bridge;
pub mod pin_ledger_bridge;
pub mod pin_session_ssot;
pub mod rpc_domains;
pub mod runtime_inbound;
pub mod runtime_wiring;
pub mod settings_compat_rpc;
pub mod shutdown;
pub mod single_instance;
pub mod supervisor;
pub mod todo_reminder_daemon;
pub mod translate_gateway;
pub mod tts_player;
pub mod update_authenticode;
pub mod update_gateway;
pub mod window_manager_ctrl;

pub use message_loop as message_window;
pub use supervisor as host_supervisor;

pub use cli::{CliParseError, HostCliOptions, StartupLaunchIntent};
pub use cli_probe::{
    HeavyDllAuditReport, StartupProbeReport, audit_heavy_dll_preload,
    enumerate_loaded_module_names, is_forbidden_heavy_dll, parse_pe_imported_dlls,
    run_startup_probe,
};
pub use compliance_guard::{ComplianceGuard, SensitiveGuardSyncOutcome, UipiHintEvaluation};
pub use composition::{HostBootConfig, HostCompositionRoot, RegisteredModuleAudit};
pub use managed_registry::{
    ChildSemanticsClass, EphemeralCircuitBreaker, ManagedChildRegistry, ManagedProcessBackend,
    ManagedSpawnOutcome, ManagedSpawnRequest, ResidentExitAction, ResidentRole,
    Win32ManagedProcessBackend, WorkerMode,
};
pub use message_loop::{
    HostMessageContext, HostMessageDispatchResult, HostMessageWindow, KeyboardPipeline,
};
pub use pin_session_ssot::{
    AlwaysOnTopRecord, AuxiliaryOverlayState, LedgerRect, OverlayLedgerSnapshot,
    OverlaySessionLedger, PinSessionRecord, TrayMinimizedRecord, Win32WindowRestoreBackend,
    WindowRestoreBackend,
};
pub use runtime_wiring::P1RuntimeCoordinator;
pub use shutdown::HostShutdownController;
pub use single_instance::{
    ForwardCommand, SingleInstanceGuard, SingleInstanceOutcome, build_scoped_mutex_name,
    find_existing_host_window, forward_command_to_running_instance, try_acquire_single_instance,
};
pub use supervisor::{
    ChildLaunchSpec, DomainRuntimeState, DomainSlotSnapshot, HostSupervisor, HungCheckOutcome,
    HungHostRecoveryPolicy, HungWindowProber, ProcessSpawner, SupervisedDomain,
    Win32HungWindowProber, Win32ProcessSpawner, grant_foreground_if_allowed,
    is_interactive_window_reveal_command, probe_process_has_hung_top_window,
    resolve_host_bin_dir, should_grant_foreground_for_host_command,
    should_grant_foreground_for_host_command_payload, should_grant_foreground_for_host_event,
};
