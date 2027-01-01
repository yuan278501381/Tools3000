//! 开机自启动领域单一事实源引擎 (`autostart_manager.rs`)。
//!
//! 世界级架构设计（对齐 PowerToys / ShareX / Everything / PixPin 最佳实践）：
//! 1. **互斥双通道按权限分流**：
//!    - 管理员模式 (`run_as_admin == true`)：独占 **Task Scheduler 2.0 原生 COM API**
//!      (`ITaskService` / `ITaskFolder::RegisterTaskDefinition`)，零 `schtasks.exe` 子进程、
//!      零临时 XML 文件、零杀软命令行启发式告警；绑定当前用户精确 SID、工作目录、
//!      `PT3S` 登录延迟、电池运行不中断、`ExecutionTimeLimit=PT0S` 无超时与 `D:(A;;FA;;;WD)` ACL；
//!    - 普通权限模式 (`run_as_admin == false`)：独占 **Win32 原生注册表 API (`HKCU\...\Run`)**，
//!      并完整适配 Windows 10/11 任务管理器 `Explorer\StartupApproved\Run` 禁用位读写，
//!      让用户在 Windows 原生「任务管理器 -> 启动应用」直接可见可管，且附带 `--autostart --no-elevate`；
//!    - 任一通道启用时自动清理另一通道，杜绝双启；
//! 2. **OS 即真相 (OS-Authoritative SSOT)**：
//!    - 实时探测 Task Scheduler（含 `IRegisteredTask::Enabled` + `RunLevel` + `ExecAction::Path`）
//!      与 `HKCU\Run` + `StartupApproved\Run`，带进程内短缓存与写操作立即失效；
//!    - 严格区分 5 种健康态：`Active` / `DisabledByOs` / `PathStale` / `PrivilegeMismatch` / `Inactive`；
//!    - **尊重用户主权**：若检测到 `DisabledByOs`（用户在任务管理器或任务计划程序手动禁用），
//!      启动期绝不偷偷复活，仅在 UI 如实反映关闭态；用户主动在软件内重新开启时清除禁用位恢复；
//! 3. **零冗余 UAC 权限协同**：
//!    - Medium-IL 下开启管理员自启绝不静默降级写无 `--no-elevate` 的 `HKCU\Run`（防每次开机弹 UAC），
//!      而是经 `ShellExecuteExW(runas, --register-autostart --autostart-admin)` 显式提权，取消则诚实报错回滚；
//!    - Medium-IL 下关闭高权限计划任务遇到 `AccessDenied` 时按需提权清理，取消则诚实回滚，绝不假关；
//!    - 普通权限切换为管理员重启后，新 High-IL 宿主在 `reconcile_on_startup` 中零二次 UAC 原地升级通道；
//! 4. **依赖倒置可离线单测**：所有核心策略逻辑面向 `AutoStartOsBackend` trait 编写，100% 离线验证。

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use t3k_isolation::constants::PROD_NAMESPACE_PREFIX;
use t3k_system::autostart_policy::{AutoStartPolicy, AutoStartTargetDecision};
use t3k_system::constants::{
    AUTOSTART_HKCU_RUN_SUBKEY, AUTOSTART_HKCU_RUN_VALUE_NAME, AUTOSTART_LOGON_DELAY_ISO8601,
    AUTOSTART_LOGON_DELAY_SECONDS, AUTOSTART_STARTUP_APPROVED_RUN_SUBKEY,
    AUTOSTART_TASK_FOLDER_NAME, AUTOSTART_TASK_SDDL_EVERYONE_FA,
};

/// OS 状态查询缓存 TTL（避免设置页轮询频繁初始化 COM；任意写操作立即失效缓存）。
const STATUS_CACHE_TTL: Duration = Duration::from_secs(3);
/// 提权辅助进程 (`--register-autostart` / `--unregister-autostart`) 最长等待时长。
const ELEVATED_HELPER_WAIT_MS: u32 = 15_000;

/// 当前实际生效的自启动通道。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoStartChannel {
    None,
    TaskSchedulerHighest,
    TaskSchedulerLimited,
    HkcuRun,
}

impl AutoStartChannel {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::TaskSchedulerHighest => "scheduled_task_highest",
            Self::TaskSchedulerLimited => "scheduled_task_limited",
            Self::HkcuRun => "hkcu_run",
        }
    }
}

/// 开机自启动 5 态健康诊断模型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoStartHealthState {
    /// OS 已有效启用，且路径与权限均匹配当前配置。
    Active,
    /// 条目存在，但已被用户在 Windows 任务管理器 (`StartupApproved`) 或任务计划程序手动禁用。
    DisabledByOs,
    /// 条目启用，但指向已过时/其他目录的可执行文件（如便携版搬家或换目录重装）。
    PathStale,
    /// 条目启用，但通道权限等级与期望 `runAsAdmin` 不匹配（如刚提权切换待原地升级）。
    PrivilegeMismatch,
    /// OS 中无任何注册条目。
    Inactive,
}

impl AutoStartHealthState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::DisabledByOs => "disabled_by_os",
            Self::PathStale => "path_stale",
            Self::PrivilegeMismatch => "privilege_mismatch",
            Self::Inactive => "inactive",
        }
    }
}

/// 面向 UI / RPC / 诊断面板的权威自启动状态快照。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoStartStatus {
    pub enabled: bool,
    pub health: AutoStartHealthState,
    pub channel: AutoStartChannel,
    pub task_path: String,
    pub target_exe: Option<String>,
    pub disabled_by_os: bool,
    pub path_mismatch: bool,
    pub privilege_mismatch: bool,
    pub delay_seconds: u32,
}

/// 应用开机自启动变更的结果描述。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoStartApplyResult {
    pub applied_to_os: bool,
    pub mode: &'static str,
    pub task_path: String,
    pub detail: String,
}

/// 启动期无 UAC 自愈结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartupReconcileOutcome {
    SkippedNonProduction,
    NoActionNeeded(AutoStartHealthState),
    MigratedConfigFromOs(bool),
    UpgradedPrivilegeChannel,
    RepairedStalePath,
    RespectedOsDisabled,
    SkippedNeedsElevation,
}

/// 自启动操作结构化错误（严禁静默吞错或假装成功）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutoStartError {
    ElevationCancelled,
    AccessDenied(String),
    BlockedNonProduction(String),
    OsFailure(String),
}

impl AutoStartError {
    pub const fn error_code(&self) -> &'static str {
        match self {
            Self::ElevationCancelled => "AUTOSTART_ELEVATION_CANCELLED",
            Self::AccessDenied(_) => "AUTOSTART_ACCESS_DENIED",
            Self::BlockedNonProduction(_) => "AUTOSTART_BLOCKED_NON_PRODUCTION",
            Self::OsFailure(_) => "AUTOSTART_APPLY_FAILED",
        }
    }
}

impl std::fmt::Display for AutoStartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ElevationCancelled => {
                write!(f, "AUTOSTART_ELEVATION_CANCELLED: 用户取消了管理员权限确认")
            }
            Self::AccessDenied(msg) => write!(f, "AUTOSTART_ACCESS_DENIED: {msg}"),
            Self::BlockedNonProduction(msg) => {
                write!(f, "AUTOSTART_BLOCKED_NON_PRODUCTION: {msg}")
            }
            Self::OsFailure(msg) => write!(f, "AUTOSTART_APPLY_FAILED: {msg}"),
        }
    }
}

/// OS 计划任务探测原始记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledTaskRecord {
    pub enabled: bool,
    pub highest_run_level: bool,
    pub exe_path: String,
    pub arguments: String,
}

/// OS `HKCU\...\Run` 探测原始记录（含 `StartupApproved` 禁用位）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HkcuRunRecord {
    pub command_line: String,
    pub disabled_by_startup_approved: bool,
}

/// 创建/更新 Task Scheduler 计划任务的完整规范。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRegisterSpec {
    pub folder_name: String,
    pub task_name: String,
    pub principal_user_id: String,
    pub trigger_user_id: String,
    pub exe_path: PathBuf,
    pub working_dir: PathBuf,
    pub arguments: String,
    pub highest_run_level: bool,
    pub delay_iso8601: String,
}

/// 依赖倒置：Windows 自启动 OS 后端抽象（生产走原生 COM/Win32，测试走纯内存 Mock）。
pub trait AutoStartOsBackend: Send + Sync {
    fn current_username(&self) -> String;
    fn resolve_user_sid_or_account(&self, target_user: Option<&str>) -> String;
    fn is_current_process_elevated(&self) -> bool;
    fn detect_installed_production_exe(&self) -> Option<PathBuf>;

    fn query_scheduled_task(&self, folder_name: &str, task_name: &str) -> Option<ScheduledTaskRecord>;
    fn register_scheduled_task(&self, spec: &TaskRegisterSpec) -> Result<(), AutoStartError>;
    /// 删除计划任务：`Ok(true)` 表示实际删除，`Ok(false)` 表示原本不存在，`Err` 表示失败（含拒绝访问）。
    fn delete_scheduled_task(
        &self,
        folder_name: &str,
        task_name: &str,
    ) -> Result<bool, AutoStartError>;

    fn query_hkcu_run(&self) -> Option<HkcuRunRecord>;
    fn set_hkcu_run(&self, command_line: &str) -> Result<(), AutoStartError>;
    fn delete_hkcu_run(&self) -> Result<(), AutoStartError>;

    /// 在普通权限需要写入或删除高权限计划任务时，通过 `ShellExecuteExW("runas")` 拉起提权辅助进程。
    fn run_elevated_autostart_helper(
        &self,
        exe_path: &Path,
        args: &[&str],
    ) -> Result<(), AutoStartError>;
}

// ── 进程内轻量状态缓存（写操作自增 epoch 立即失效） ─────────────────────────

struct CachedStatusEntry {
    epoch: u64,
    captured_at: Instant,
    want_admin: bool,
    exe_norm: String,
    status: AutoStartStatus,
}

static CACHE_EPOCH: AtomicU64 = AtomicU64::new(1);
static STATUS_CACHE: OnceLock<Mutex<Option<CachedStatusEntry>>> = OnceLock::new();

pub fn invalidate_autostart_status_cache() {
    CACHE_EPOCH.fetch_add(1, Ordering::AcqRel);
    if let Some(lock) = STATUS_CACHE.get()
        && let Ok(mut guard) = lock.lock()
    {
        *guard = None;
    }
}

fn is_sandbox_or_test(namespace_prefix: &str, probe_mode: bool) -> bool {
    cfg!(test)
        || probe_mode
        || AutoStartPolicy::is_test_mode_env()
        || namespace_prefix != PROD_NAMESPACE_PREFIX
}

/// 纯核心评估器：结合 OS 双通道探测记录 + 当前 exe 路径 + 期望权限，计算 5 态权威诊断快照。
pub fn evaluate_autostart_status(
    backend: &dyn AutoStartOsBackend,
    current_exe: &Path,
    want_admin: bool,
    target_user_override: Option<&str>,
) -> AutoStartStatus {
    let user = target_user_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| backend.current_username());
    let task_name = AutoStartPolicy::task_name_for_user(&user);
    let task_path = AutoStartPolicy::full_task_path_for_user(&user);

    // 确定用于路径比对的期望可执行文件（开发环境若本机有安装版，对齐安装版避免误判漂移）
    let expected_exe = if AutoStartPolicy::is_non_production_binary(current_exe) {
        backend
            .detect_installed_production_exe()
            .unwrap_or_else(|| current_exe.to_path_buf())
    } else {
        current_exe.to_path_buf()
    };
    let expected_norm = AutoStartPolicy::normalize_executable_path(&expected_exe.to_string_lossy());

    let task_rec = backend.query_scheduled_task(AUTOSTART_TASK_FOLDER_NAME, &task_name);
    let run_rec = backend.query_hkcu_run();

    // 1. 优先评估 Task Scheduler 条目（若已启用，优先于禁用态 Run 条目）
    if let Some(task) = task_rec.as_ref() {
        let channel = if task.highest_run_level {
            AutoStartChannel::TaskSchedulerHighest
        } else {
            AutoStartChannel::TaskSchedulerLimited
        };
        let task_norm = AutoStartPolicy::normalize_executable_path(&task.exe_path);
        let path_mismatch = task_norm.is_empty() || task_norm != expected_norm;
        // 管理员期望 Highest 计划任务；普通权限模式应走 HKCU Run（故任务计划存在视为权限通道不匹配）
        let privilege_mismatch = if want_admin {
            !task.highest_run_level
        } else {
            task.highest_run_level
        };

        if !task.enabled {
            // 计划任务被手动禁用时，若 HKCU Run 处于有效启用态则以 HKCU Run 为准，否则回报 DisabledByOs
            if let Some(run) = run_rec.as_ref()
                && !run.disabled_by_startup_approved
            {
                return build_hkcu_run_status(
                    run,
                    &expected_exe,
                    want_admin,
                    task_path,
                );
            }
            return AutoStartStatus {
                enabled: false,
                health: AutoStartHealthState::DisabledByOs,
                channel,
                task_path,
                target_exe: (!task.exe_path.is_empty()).then(|| task.exe_path.clone()),
                disabled_by_os: true,
                path_mismatch,
                privilege_mismatch,
                delay_seconds: AUTOSTART_LOGON_DELAY_SECONDS,
            };
        }

        let health = if path_mismatch {
            AutoStartHealthState::PathStale
        } else if privilege_mismatch {
            AutoStartHealthState::PrivilegeMismatch
        } else {
            AutoStartHealthState::Active
        };
        return AutoStartStatus {
            enabled: true,
            health,
            channel,
            task_path,
            target_exe: (!task.exe_path.is_empty()).then(|| task.exe_path.clone()),
            disabled_by_os: false,
            path_mismatch,
            privilege_mismatch,
            delay_seconds: AUTOSTART_LOGON_DELAY_SECONDS,
        };
    }

    // 2. 评估 HKCU\...\Run 条目（含 StartupApproved\Run 禁用位）
    if let Some(run) = run_rec.as_ref() {
        return build_hkcu_run_status(run, &expected_exe, want_admin, task_path);
    }

    AutoStartStatus {
        enabled: false,
        health: AutoStartHealthState::Inactive,
        channel: AutoStartChannel::None,
        task_path,
        target_exe: None,
        disabled_by_os: false,
        path_mismatch: false,
        privilege_mismatch: false,
        delay_seconds: AUTOSTART_LOGON_DELAY_SECONDS,
    }
}

fn build_hkcu_run_status(
    run: &HkcuRunRecord,
    expected_exe: &Path,
    want_admin: bool,
    task_path: String,
) -> AutoStartStatus {
    let extracted_exe = AutoStartPolicy::extract_executable_from_command_line(&run.command_line);
    let path_mismatch = !AutoStartPolicy::command_line_targets_executable(&run.command_line, expected_exe);
    // 期望管理员权限但当前落在 HKCU\Run 通道 -> 权限不匹配（否则开机必弹 UAC）
    let privilege_mismatch = want_admin;

    if run.disabled_by_startup_approved {
        return AutoStartStatus {
            enabled: false,
            health: AutoStartHealthState::DisabledByOs,
            channel: AutoStartChannel::HkcuRun,
            task_path,
            target_exe: (!extracted_exe.is_empty()).then_some(extracted_exe),
            disabled_by_os: true,
            path_mismatch,
            privilege_mismatch,
            delay_seconds: AUTOSTART_LOGON_DELAY_SECONDS,
        };
    }

    let health = if path_mismatch {
        AutoStartHealthState::PathStale
    } else if privilege_mismatch {
        AutoStartHealthState::PrivilegeMismatch
    } else {
        AutoStartHealthState::Active
    };

    AutoStartStatus {
        enabled: true,
        health,
        channel: AutoStartChannel::HkcuRun,
        task_path,
        target_exe: (!extracted_exe.is_empty()).then_some(extracted_exe),
        disabled_by_os: false,
        path_mismatch,
        privilege_mismatch,
        delay_seconds: AUTOSTART_LOGON_DELAY_SECONDS,
    }
}

/// 核心应用器（可注入任意 `AutoStartOsBackend`）：按权限互斥双通道原子启用或清理开机自启动。
#[allow(clippy::too_many_arguments)]
pub fn apply_autostart_with_backend(
    backend: &dyn AutoStartOsBackend,
    enabled: bool,
    current_exe: &Path,
    namespace_prefix: &str,
    probe_mode: bool,
    run_as_admin: bool,
    allow_uac_helper: bool,
    target_user_override: Option<&str>,
) -> Result<AutoStartApplyResult, AutoStartError> {
    apply_autostart_core(
        backend,
        enabled,
        current_exe,
        is_sandbox_or_test(namespace_prefix, probe_mode),
        run_as_admin,
        allow_uac_helper,
        target_user_override,
    )
}

#[allow(clippy::too_many_arguments)]
fn apply_autostart_core(
    backend: &dyn AutoStartOsBackend,
    enabled: bool,
    current_exe: &Path,
    sandbox_or_test: bool,
    run_as_admin: bool,
    allow_uac_helper: bool,
    target_user_override: Option<&str>,
) -> Result<AutoStartApplyResult, AutoStartError> {
    let user = target_user_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| backend.current_username());
    let task_name = AutoStartPolicy::task_name_for_user(&user);
    let task_path = AutoStartPolicy::full_task_path_for_user(&user);

    // 沙箱 / 单测 / 隔离命名空间熔断，绝不触碰宿主机 OS 注册态
    if sandbox_or_test {
        return Ok(AutoStartApplyResult {
            applied_to_os: false,
            mode: "sandbox_skipped",
            task_path,
            detail: "skipped OS autostart mutation in test/sandbox mode".to_string(),
        });
    }

    let installed_prod = backend.detect_installed_production_exe();
    let decision = AutoStartPolicy::resolve_registration_target(
        current_exe,
        installed_prod.as_deref(),
        false,
    );

    let target_exe = match decision {
        AutoStartTargetDecision::SkipTestMode => {
            return Ok(AutoStartApplyResult {
                applied_to_os: false,
                mode: "sandbox_skipped",
                task_path,
                detail: "skipped OS autostart mutation in test mode".to_string(),
            });
        }
        AutoStartTargetDecision::BlockedNonProduction => {
            return Err(AutoStartError::BlockedNonProduction(
                "当前运行于开发/测试构建目录且系统未安装正式版，已禁止写入系统开机自启".to_string(),
            ));
        }
        AutoStartTargetDecision::RegisterExecutable(p)
        | AutoStartTargetDecision::FallbackToProduction(p) => p,
    };

    if enabled {
        if run_as_admin {
            // ── 通道 A：管理员模式 -> Task Scheduler 2.0 原生 COM (HighestAvailable + PT3S) ──
            if backend.is_current_process_elevated() {
                let user_id = backend.resolve_user_sid_or_account(target_user_override);
                let working_dir = target_exe
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| PathBuf::from("."));
                let spec = TaskRegisterSpec {
                    folder_name: AUTOSTART_TASK_FOLDER_NAME.to_string(),
                    task_name: task_name.clone(),
                    principal_user_id: user_id.clone(),
                    trigger_user_id: user_id,
                    exe_path: target_exe.clone(),
                    working_dir,
                    arguments: AutoStartPolicy::build_autostart_arguments(true).to_string(),
                    highest_run_level: true,
                    delay_iso8601: AUTOSTART_LOGON_DELAY_ISO8601.to_string(),
                };
                backend.register_scheduled_task(&spec)?;
                // 互斥清理普通权限 HKCU Run 通道防止双启
                let _ = backend.delete_hkcu_run();
                invalidate_autostart_status_cache();
                return Ok(AutoStartApplyResult {
                    applied_to_os: true,
                    mode: AutoStartChannel::TaskSchedulerHighest.as_str(),
                    task_path,
                    detail: "registered HighestAvailable scheduled task via native COM (PT3S delay)"
                        .to_string(),
                });
            }

            // Medium-IL 下绝不静默降级写无 --no-elevate 的 HKCU Run（防每次开机弹 UAC）
            if !allow_uac_helper {
                return Err(AutoStartError::AccessDenied(
                    "创建管理员权限开机自启任务需要管理员权限".to_string(),
                ));
            }
            let mut helper_args = vec!["--register-autostart", "--autostart-admin"];
            let for_user_flag;
            if let Some(u) = target_user_override.map(str::trim).filter(|s| !s.is_empty()) {
                for_user_flag = format!("--for-user={u}");
                helper_args.push(&for_user_flag);
            }
            backend.run_elevated_autostart_helper(&target_exe, &helper_args)?;
            let _ = backend.delete_hkcu_run();
            invalidate_autostart_status_cache();
            return Ok(AutoStartApplyResult {
                applied_to_os: true,
                mode: AutoStartChannel::TaskSchedulerHighest.as_str(),
                task_path,
                detail: "registered HighestAvailable scheduled task via elevated helper".to_string(),
            });
        }

        // ── 通道 B：普通权限模式 -> Win32 原生 HKCU\...\Run + 清除 StartupApproved 禁用位 ──
        // 先清理残留的 Task Scheduler 计划任务防止双启
        clear_scheduled_task_with_optional_elevation(
            backend,
            &target_exe,
            &task_name,
            allow_uac_helper,
            target_user_override,
        )?;
        let cmd_line = AutoStartPolicy::build_hkcu_run_command(&target_exe, false);
        backend.set_hkcu_run(&cmd_line)?;
        invalidate_autostart_status_cache();
        Ok(AutoStartApplyResult {
            applied_to_os: true,
            mode: AutoStartChannel::HkcuRun.as_str(),
            task_path,
            detail: "registered standard-privilege HKCU Run entry and cleared StartupApproved block"
                .to_string(),
        })
    } else {
        // ── 关闭自启：互斥清理双通道（计划任务 + HKCU Run + StartupApproved），失败绝不静默假关 ──
        let deleted_task = clear_scheduled_task_with_optional_elevation(
            backend,
            &target_exe,
            &task_name,
            allow_uac_helper,
            target_user_override,
        )?;
        backend.delete_hkcu_run()?;
        invalidate_autostart_status_cache();
        Ok(AutoStartApplyResult {
            applied_to_os: true,
            mode: if deleted_task {
                "scheduled_task_deleted"
            } else {
                "cleared"
            },
            task_path,
            detail: "cleared all OS autostart entries (Task Scheduler, HKCU Run, StartupApproved)"
                .to_string(),
        })
    }
}

fn clear_scheduled_task_with_optional_elevation(
    backend: &dyn AutoStartOsBackend,
    target_exe: &Path,
    task_name: &str,
    allow_uac_helper: bool,
    target_user_override: Option<&str>,
) -> Result<bool, AutoStartError> {
    match backend.delete_scheduled_task(AUTOSTART_TASK_FOLDER_NAME, task_name) {
        Ok(deleted) => Ok(deleted),
        Err(AutoStartError::AccessDenied(reason)) => {
            if !allow_uac_helper {
                return Err(AutoStartError::AccessDenied(reason));
            }
            let mut helper_args = vec!["--unregister-autostart"];
            let for_user_flag;
            if let Some(u) = target_user_override.map(str::trim).filter(|s| !s.is_empty()) {
                for_user_flag = format!("--for-user={u}");
                helper_args.push(&for_user_flag);
            }
            backend.run_elevated_autostart_helper(target_exe, &helper_args)?;
            Ok(true)
        }
        Err(other) => Err(other),
    }
}

/// 启动期无 UAC 自愈与权限接力对账（绝不在开机启动期强弹 UAC）：
/// - 若 `config_auto_start` 为 `None`（老版本升级），从 OS 真实启用态回灌；
/// - 若 OS 处于 `DisabledByOs`（用户在任务管理器/任务计划程序手动禁用），严格尊重用户主权绝不复活；
/// - 若 `config_auto_start == Some(true)` 且发生 `PrivilegeMismatch`（例如刚从普通权限提权重启）
///   或 `PathStale`（如便携版搬家），且当前进程权限足以无 UAC 完成修复，则自动静默自愈。
pub fn reconcile_autostart_on_startup_with_backend(
    backend: &dyn AutoStartOsBackend,
    current_exe: &Path,
    namespace_prefix: &str,
    config_auto_start: Option<bool>,
    want_admin: bool,
) -> StartupReconcileOutcome {
    reconcile_autostart_core(
        backend,
        current_exe,
        is_sandbox_or_test(namespace_prefix, false),
        config_auto_start,
        want_admin,
    )
}

fn reconcile_autostart_core(
    backend: &dyn AutoStartOsBackend,
    current_exe: &Path,
    sandbox_or_test: bool,
    config_auto_start: Option<bool>,
    want_admin: bool,
) -> StartupReconcileOutcome {
    if sandbox_or_test || AutoStartPolicy::is_non_production_binary(current_exe) {
        return StartupReconcileOutcome::SkippedNonProduction;
    }

    let status = evaluate_autostart_status(backend, current_exe, want_admin, None);

    // 1. 历史配置无 /general/autoStart 键时，回灌 OS 真实启用态
    if config_auto_start.is_none() {
        return StartupReconcileOutcome::MigratedConfigFromOs(status.enabled);
    }

    let desired = config_auto_start.unwrap_or(false);
    if !desired {
        return StartupReconcileOutcome::NoActionNeeded(status.health);
    }

    // 2. 严格尊重用户在任务管理器或任务计划程序中的手动禁用操作，绝不偷偷复活
    if status.health == AutoStartHealthState::DisabledByOs {
        return StartupReconcileOutcome::RespectedOsDisabled;
    }

    // 3. 权限通道不匹配（典型场景：从普通权限开启自启后，用户切到管理员权限重启）
    // 或路径漂移（便携版移动目录 / 换目录升级）
    let can_fix_without_uac = if want_admin {
        backend.is_current_process_elevated()
    } else {
        true
    };

    match status.health {
        AutoStartHealthState::Active => StartupReconcileOutcome::NoActionNeeded(status.health),
        AutoStartHealthState::PrivilegeMismatch => {
            if !can_fix_without_uac {
                return StartupReconcileOutcome::SkippedNeedsElevation;
            }
            match apply_autostart_core(backend, true, current_exe, false, want_admin, false, None) {
                Ok(_) => StartupReconcileOutcome::UpgradedPrivilegeChannel,
                Err(AutoStartError::AccessDenied(_)) => StartupReconcileOutcome::SkippedNeedsElevation,
                Err(_) => StartupReconcileOutcome::NoActionNeeded(status.health),
            }
        }
        AutoStartHealthState::PathStale => {
            if !can_fix_without_uac {
                return StartupReconcileOutcome::SkippedNeedsElevation;
            }
            match apply_autostart_core(backend, true, current_exe, false, want_admin, false, None) {
                Ok(_) => StartupReconcileOutcome::RepairedStalePath,
                Err(AutoStartError::AccessDenied(_)) => StartupReconcileOutcome::SkippedNeedsElevation,
                Err(_) => StartupReconcileOutcome::NoActionNeeded(status.health),
            }
        }
        AutoStartHealthState::Inactive => {
            StartupReconcileOutcome::NoActionNeeded(AutoStartHealthState::Inactive)
        }
        AutoStartHealthState::DisabledByOs => StartupReconcileOutcome::RespectedOsDisabled,
    }
}

// ── 生产环境便捷入口（使用 Win32AutoStartBackend + 短缓存） ─────────────────

static WIN32_BACKEND: Win32AutoStartBackend = Win32AutoStartBackend;

pub fn win32_backend() -> &'static dyn AutoStartOsBackend {
    &WIN32_BACKEND
}

/// 查询当前开机自启动真实 OS 状态（生产带 3 秒防抖缓存；沙箱/单测安全回退配置值不触碰宿主机）。
pub fn query_autostart_status(
    current_exe: &Path,
    namespace_prefix: &str,
    probe_mode: bool,
    config_fallback_enabled: bool,
    want_admin: bool,
    force_refresh: bool,
) -> AutoStartStatus {
    let user = WIN32_BACKEND.current_username();
    let task_path = AutoStartPolicy::full_task_path_for_user(&user);

    if is_sandbox_or_test(namespace_prefix, probe_mode) {
        return AutoStartStatus {
            enabled: config_fallback_enabled,
            health: if config_fallback_enabled {
                AutoStartHealthState::Active
            } else {
                AutoStartHealthState::Inactive
            },
            channel: if !config_fallback_enabled {
                AutoStartChannel::None
            } else if want_admin {
                AutoStartChannel::TaskSchedulerHighest
            } else {
                AutoStartChannel::HkcuRun
            },
            task_path,
            target_exe: config_fallback_enabled.then(|| current_exe.display().to_string()),
            disabled_by_os: false,
            path_mismatch: false,
            privilege_mismatch: false,
            delay_seconds: AUTOSTART_LOGON_DELAY_SECONDS,
        };
    }

    let exe_norm = AutoStartPolicy::normalize_executable_path(&current_exe.to_string_lossy());
    let cur_epoch = CACHE_EPOCH.load(Ordering::Acquire);
    let cache = STATUS_CACHE.get_or_init(|| Mutex::new(None));
    if !force_refresh
        && let Ok(guard) = cache.lock()
        && let Some(entry) = guard.as_ref()
        && entry.epoch == cur_epoch
        && entry.want_admin == want_admin
        && entry.exe_norm == exe_norm
        && entry.captured_at.elapsed() < STATUS_CACHE_TTL
    {
        return entry.status.clone();
    }

    let status = evaluate_autostart_status(&WIN32_BACKEND, current_exe, want_admin, None);
    if let Ok(mut guard) = cache.lock() {
        *guard = Some(CachedStatusEntry {
            epoch: CACHE_EPOCH.load(Ordering::Acquire),
            captured_at: Instant::now(),
            want_admin,
            exe_norm,
            status: status.clone(),
        });
    }
    status
}

/// 生产入口：启用或禁用开机自启动（默认允许按需 UAC 提权辅助）。
pub fn apply_autostart(
    enabled: bool,
    current_exe: &Path,
    namespace_prefix: &str,
    probe_mode: bool,
    run_as_admin: bool,
    allow_uac_helper: bool,
    target_user_override: Option<&str>,
) -> Result<AutoStartApplyResult, AutoStartError> {
    apply_autostart_with_backend(
        &WIN32_BACKEND,
        enabled,
        current_exe,
        namespace_prefix,
        probe_mode,
        run_as_admin,
        allow_uac_helper,
        target_user_override,
    )
}

/// 生产入口：宿主启动期无 UAC 自愈与权限协同对账。
pub fn reconcile_autostart_on_startup(
    current_exe: &Path,
    namespace_prefix: &str,
    config_auto_start: Option<bool>,
    want_admin: bool,
) -> StartupReconcileOutcome {
    reconcile_autostart_on_startup_with_backend(
        &WIN32_BACKEND,
        current_exe,
        namespace_prefix,
        config_auto_start,
        want_admin,
    )
}

/// 严格校验目标用户名并提取单层账户名（拒绝 `/`、`..`、多段 `\`、流/通配符与控制字符）。
pub(crate) fn sanitize_target_username_leaf(target_user: &str) -> Option<&str> {
    let trimmed = target_user.trim();
    if trimmed.is_empty() {
        return None;
    }
    let leaf = match trimmed.split_once('\\') {
        Some((domain, user)) => {
            let dom = domain.trim();
            if dom.is_empty()
                || dom == "."
                || dom == ".."
                || dom.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|', '\0'])
                || dom.chars().any(char::is_control)
                || user.contains('\\')
            {
                return None;
            }
            user.trim()
        }
        None => trimmed,
    };
    if leaf.is_empty()
        || leaf == "."
        || leaf == ".."
        || leaf.ends_with('.')
        || leaf.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|', '\0'])
        || leaf.chars().any(char::is_control)
    {
        return None;
    }
    Some(leaf)
}

/// 严格按 Win32 `CommandLineToArgvW` 规则转义命令行参数（正确倍增引号前及末尾反斜杠）。
pub(crate) fn quote_win32_arg(arg: &str) -> String {
    if !arg.is_empty()
        && !arg
            .chars()
            .any(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0b' | '"'))
    {
        return arg.to_string();
    }
    let mut out = String::with_capacity(arg.len() + 4);
    out.push('"');
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                for _ in 0..(backslashes * 2 + 1) {
                    out.push('\\');
                }
                out.push('"');
                backslashes = 0;
            }
            other => {
                for _ in 0..backslashes {
                    out.push('\\');
                }
                backslashes = 0;
                out.push(other);
            }
        }
    }
    for _ in 0..(backslashes * 2) {
        out.push('\\');
    }
    out.push('"');
    out
}

/// 跨账户安装辅助：若显式指定 `--for-user <User>` 且与当前提权账户不同，解析目标用户的数据目录。
pub fn resolve_data_dir_for_target_user(
    target_user: &str,
    fallback_data_dir: &Path,
    namespace_prefix: &str,
) -> PathBuf {
    let trimmed = target_user.trim();
    if trimmed.is_empty() {
        return fallback_data_dir.to_path_buf();
    }
    let ns_clean = namespace_prefix.trim();
    if ns_clean.is_empty()
        || ns_clean == "."
        || ns_clean == ".."
        || ns_clean.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|', '\0'])
    {
        return fallback_data_dir.to_path_buf();
    }
    let Some(bare_user) = sanitize_target_username_leaf(trimmed) else {
        return fallback_data_dir.to_path_buf();
    };
    let current = WIN32_BACKEND.current_username();
    if trimmed.eq_ignore_ascii_case(&current) || bare_user.eq_ignore_ascii_case(&current) {
        return fallback_data_dir.to_path_buf();
    }
    let sys_drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string());
    let candidate = PathBuf::from(sys_drive)
        .join("Users")
        .join(bare_user)
        .join("AppData")
        .join("Local")
        .join(ns_clean);
    if candidate.parent().is_some_and(Path::is_dir) {
        candidate
    } else {
        fallback_data_dir.to_path_buf()
    }
}

/// 将真实 OS 开机自启状态快照注入 `general.getSettings` 返回对象（收口 SSOT，避免调用方散落组装）。
pub fn enrich_general_settings_with_autostart(
    obj: &mut serde_json::Map<String, serde_json::Value>,
    namespace_prefix: &str,
    bin_dir: &Path,
) {
    let cfg_auto_start = obj
        .get("autoStart")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let want_admin = obj
        .get("runAsAdmin")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(true);
    let current_exe = std::env::current_exe()
        .unwrap_or_else(|_| bin_dir.join(crate::constants::EXE_HOST_CORE));
    let status = query_autostart_status(
        &current_exe,
        namespace_prefix,
        false,
        cfg_auto_start,
        want_admin,
        false,
    );
    obj.insert("autoStart".to_string(), serde_json::json!(status.enabled));
    obj.insert(
        "autoStartMode".to_string(),
        serde_json::json!(status.channel.as_str()),
    );
    obj.insert(
        "autoStartHealth".to_string(),
        serde_json::json!(status.health.as_str()),
    );
    obj.insert(
        "autoStartDisabledByOs".to_string(),
        serde_json::json!(status.disabled_by_os),
    );
}

/// 在 `general.updateSettings` 写盘前处理外部显式传入的 `autoStart` 字段（强一致：OS 失败则阻断写假 JSON）。
pub fn apply_explicit_autostart_patch_if_present(
    payload: &serde_json::Value,
    cfg: &t3k_config::ConfigStore,
    namespace_prefix: &str,
) -> Result<(), AutoStartError> {
    let Some(desired_autostart) = payload.get("autoStart").and_then(serde_json::Value::as_bool)
    else {
        return Ok(());
    };
    let exe_path = std::env::current_exe().unwrap_or_else(|_| {
        crate::supervisor::resolve_host_bin_dir().join(crate::constants::EXE_HOST_CORE)
    });
    let effective_admin = payload
        .get("runAsAdmin")
        .and_then(serde_json::Value::as_bool)
        .or_else(|| {
            cfg.get_value("/general/runAsAdmin")
                .and_then(|v| v.as_bool())
        })
        .unwrap_or(true);
    apply_autostart(
        desired_autostart,
        &exe_path,
        namespace_prefix,
        false,
        effective_admin,
        true,
        None,
    )
    .map(|_| ())
}

/// 在 `general.updateSettings` 修改 `runAsAdmin` 后执行零多余 UAC 的自启动通道协同：
/// - 若已开启自启且当前权限足以无 UAC 切换（例如 High-IL 降权或已在管理员态），立刻原地同步；
/// - 若当前是 Medium-IL 且要切到管理员（即将触发 `app.restartElevated` 弹一次 UAC），绝不盲写
///   降级 `HKCU\Run`，而是交由提权重启后的新管理员进程在启动自愈里零二次 UAC 自动升级。
pub fn sync_autostart_after_admin_toggle(
    payload: &serde_json::Value,
    cfg: &t3k_config::ConfigStore,
    namespace_prefix: &str,
    want_admin: bool,
    currently_elevated: bool,
) {
    if payload.get("autoStart").is_some() {
        return;
    }
    if !cfg
        .get_value("/general/autoStart")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        return;
    }
    if want_admin && !currently_elevated {
        return;
    }
    let exe_path = std::env::current_exe().unwrap_or_else(|_| {
        crate::supervisor::resolve_host_bin_dir().join(crate::constants::EXE_HOST_CORE)
    });
    if let Err(err) = apply_autostart(true, &exe_path, namespace_prefix, false, want_admin, false, None) {
        t3k_logging::t3k_warn!(
            "切换 runAsAdmin={want_admin} 时同步开机自启通道失败: {err}"
        );
    }
}

/// 可随时响应关闭信号的可中断毫秒延迟（用于开机自启两段式错峰，绝不拖慢 OS 关机）。
pub fn sleep_interruptible_ms<F: Fn() -> bool>(total_ms: u32, is_shutting_down: &F) -> bool {
    let mut remaining = u64::from(total_ms);
    while remaining > 0 {
        if is_shutting_down() {
            return false;
        }
        let step = remaining.min(200);
        std::thread::sleep(Duration::from_millis(step));
        remaining -= step;
    }
    !is_shutting_down()
}

/// 在后台异步线程中执行两段式错峰启动任务（持久化贴图恢复、首次更新检查与无 UAC 自启对账）。
///
/// - 常规启动：贴图立即恢复、更新检查 300ms、自启对账 800ms；
/// - `--autostart` 开机自启模式：贴图错峰 2s（避开登录期 DWM/多屏 DPI 竞态）、
///   自启对账 4s、首次更新探测错峰 20s（零抢占开机磁盘与网络 I/O）。
pub fn spawn_startup_staggered_tasks(
    coord: std::sync::Arc<crate::runtime_wiring::P1RuntimeCoordinator>,
    autostart_launch: bool,
) {
    // 1. 持久化贴图会话恢复
    let c_pin = std::sync::Arc::clone(&coord);
    let _ = std::thread::Builder::new()
        .name("t3k-pin-startup-restore".into())
        .spawn(move || {
            let delay_ms = if autostart_launch {
                crate::message_loop::AUTOSTART_PIN_RESTORE_DELAY_MS
            } else {
                0
            };
            if delay_ms > 0 && !sleep_interruptible_ms(delay_ms, &|| c_pin.is_shutting_down()) {
                return;
            }
            if !c_pin.is_shutting_down() {
                let _ = crate::pin_ledger_bridge::restore_pins_on_startup_if_enabled(
                    &c_pin,
                    crate::runtime_wiring::monotonic_ms(),
                );
            }
        });

    // 2. 首次后台更新探测（严格遵循 checkUpdates / airgap_mode）
    if let Some(upd) = coord.clone_update_service() {
        let c_upd = std::sync::Arc::clone(&coord);
        let _ = std::thread::Builder::new()
            .name("t3k-startup-update".into())
            .spawn(move || {
                let delay_ms = if autostart_launch {
                    crate::message_loop::AUTOSTART_STARTUP_UPDATE_DELAY_MS
                } else {
                    300
                };
                if !sleep_interruptible_ms(delay_ms, &|| c_upd.is_shutting_down()) {
                    return;
                }
                let _ = upd.check_for_updates(false);
                c_upd.sync_update_badge_to_tray();
                c_upd.flush_persisted_config_now();
            });
    }

    // 3. 无 UAC 开机自启对账（老版本迁移、提权重启接力升级、便携版搬家路径修复、尊重 OS 手动禁用）
    let c_rec = std::sync::Arc::clone(&coord);
    let _ = std::thread::Builder::new()
        .name("t3k-autostart-reconcile".into())
        .spawn(move || {
            let delay_ms = if autostart_launch { 4_000 } else { 800 };
            if !sleep_interruptible_ms(delay_ms, &|| c_rec.is_shutting_down()) {
                return;
            }
            let Ok(current_exe) = std::env::current_exe() else {
                return;
            };
            let cfg = c_rec.config_store();
            let config_auto_start = cfg
                .get_value("/general/autoStart")
                .and_then(|v| v.as_bool());
            let want_admin = cfg
                .get_value("/general/runAsAdmin")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let outcome = reconcile_autostart_on_startup(
                &current_exe,
                c_rec.namespace_prefix(),
                config_auto_start,
                want_admin,
            );
            match outcome {
                StartupReconcileOutcome::MigratedConfigFromOs(enabled) => {
                    let _ = cfg.set_value("/general/autoStart", serde_json::json!(enabled));
                    c_rec.flush_persisted_config_now();
                    t3k_logging::t3k_info!(
                        "开机自启首次迁移：已从系统真实状态回灌 /general/autoStart={enabled}"
                    );
                }
                StartupReconcileOutcome::UpgradedPrivilegeChannel => {
                    t3k_logging::t3k_info!(
                        "开机自启权限接力成功：已零弹窗原地对齐当前运行权限通道 (want_admin={want_admin})"
                    );
                }
                StartupReconcileOutcome::RepairedStalePath => {
                    t3k_logging::t3k_info!(
                        "开机自启路径自愈成功：已同步更新至当前程序路径 {}",
                        current_exe.display()
                    );
                }
                StartupReconcileOutcome::RespectedOsDisabled => {
                    t3k_logging::t3k_info!(
                        "检测到开机自启已在 Windows 任务管理器或任务计划程序被手动禁用，尊重用户设置不自动恢复"
                    );
                }
                StartupReconcileOutcome::SkippedNeedsElevation => {
                    t3k_logging::t3k_warn!(
                        "开机自启通道与当前权限/路径不完全一致，因启动期不主动弹 UAC 暂跳过自动修复"
                    );
                }
                StartupReconcileOutcome::SkippedNonProduction
                | StartupReconcileOutcome::NoActionNeeded(_) => {}
            }
        });
}

// ── Win32 原生零子进程实现 (`ITaskService` COM + `Reg*ExW` Registry API) ────

pub struct Win32AutoStartBackend;

#[cfg(windows)]
mod win32_impl {
    use super::*;

    use std::ffi::c_void;
    use windows::Win32::Foundation::{
        CloseHandle, E_ACCESSDENIED, ERROR_ACCESS_DENIED, ERROR_CANCELLED, ERROR_FILE_NOT_FOUND,
        ERROR_PATH_NOT_FOUND, GetLastError, HLOCAL, HWND, LocalFree, RPC_E_CHANGED_MODE,
        VARIANT_BOOL, WAIT_OBJECT_0,
    };
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows::Win32::Security::{PSID, SID_NAME_USE};
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
        CoInitializeEx, CoUninitialize,
    };
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_READ, KEY_SET_VALUE,
        REG_BINARY, REG_SZ, REG_VALUE_TYPE, RegCloseKey, RegCreateKeyExW, RegDeleteValueW,
        RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    };
    use windows::Win32::System::TaskScheduler::{
        IExecAction, ILogonTrigger, ITaskFolder, ITaskService, TASK_ACTION_EXEC,
        TASK_CREATE_OR_UPDATE, TASK_INSTANCES_IGNORE_NEW, TASK_LOGON_INTERACTIVE_TOKEN,
        TASK_RUNLEVEL_HIGHEST, TASK_RUNLEVEL_LUA, TASK_TRIGGER_LOGON, TaskScheduler,
    };
    use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
    use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
    use windows::core::{BSTR, HRESULT, Interface, PCWSTR, PWSTR};

    const VARIANT_TRUE: VARIANT_BOOL = VARIANT_BOOL(-1);
    const VARIANT_FALSE: VARIANT_BOOL = VARIANT_BOOL(0);

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn GetUserNameW(lpBuffer: *mut u16, pcbBuffer: *mut u32) -> i32;
        fn LookupAccountNameW(
            lpSystemName: *const u16,
            lpAccountName: *const u16,
            Sid: *mut c_void,
            cbSid: *mut u32,
            ReferencedDomainName: *mut u16,
            cchReferencedDomainName: *mut u32,
            peUse: *mut SID_NAME_USE,
        ) -> i32;
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn is_not_found_hr(hr: HRESULT) -> bool {
        hr == ERROR_FILE_NOT_FOUND.to_hresult() || hr == ERROR_PATH_NOT_FOUND.to_hresult()
    }

    fn is_access_denied_hr(hr: HRESULT) -> bool {
        hr == E_ACCESSDENIED || hr == ERROR_ACCESS_DENIED.to_hresult()
    }

    fn map_com_error(op: &str, err: &windows::core::Error) -> AutoStartError {
        if is_access_denied_hr(err.code()) {
            AutoStartError::AccessDenied(format!("{op}: {err}"))
        } else {
            AutoStartError::OsFailure(format!("{op}: {err}"))
        }
    }

    struct ScopedComGuard {
        need_uninit: bool,
        ready: bool,
    }

    impl ScopedComGuard {
        fn init() -> Self {
            let hr = unsafe {
                CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)
            };
            if hr.is_ok() {
                Self {
                    need_uninit: true,
                    ready: true,
                }
            } else if hr == RPC_E_CHANGED_MODE {
                Self {
                    need_uninit: false,
                    ready: true,
                }
            } else {
                Self {
                    need_uninit: false,
                    ready: false,
                }
            }
        }
    }

    impl Drop for ScopedComGuard {
        fn drop(&mut self) {
            if self.need_uninit {
                unsafe { CoUninitialize() };
            }
        }
    }

    fn connect_task_service() -> Result<ITaskService, AutoStartError> {
        let service: ITaskService =
            unsafe { CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER) }
                .map_err(|e| map_com_error("CoCreateInstance(TaskScheduler)", &e))?;
        let empty = VARIANT::default();
        unsafe { service.Connect(&empty, &empty, &empty, &empty) }
            .map_err(|e| map_com_error("ITaskService::Connect", &e))?;
        Ok(service)
    }

    fn get_or_create_folder(
        service: &ITaskService,
        folder_name: &str,
    ) -> Result<ITaskFolder, AutoStartError> {
        let full_path = format!(r"\{}", folder_name.trim_start_matches('\\'));
        let full_bstr = BSTR::from(full_path.as_str());
        if let Ok(folder) = unsafe { service.GetFolder(&full_bstr) } {
            return Ok(folder);
        }
        let root = unsafe { service.GetFolder(&BSTR::from(r"\")) }
            .map_err(|e| map_com_error("ITaskService::GetFolder(\\)", &e))?;
        let sub_bstr = BSTR::from(folder_name.trim_start_matches('\\'));
        let empty = VARIANT::default();
        unsafe { root.CreateFolder(&sub_bstr, &empty) }
            .map_err(|e| map_com_error("ITaskFolder::CreateFolder", &e))
    }

    fn lookup_sid_string_for_account(account: &str) -> Option<String> {
        let acct_w = to_wide_null(account);
        let mut sid_len = 0u32;
        let mut dom_len = 0u32;
        let mut sid_use = SID_NAME_USE::default();
        unsafe {
            let _ = LookupAccountNameW(
                std::ptr::null(),
                acct_w.as_ptr(),
                std::ptr::null_mut(),
                &mut sid_len,
                std::ptr::null_mut(),
                &mut dom_len,
                &mut sid_use,
            );
        }
        if sid_len == 0 {
            return None;
        }
        let mut sid_buf = vec![0u8; sid_len as usize];
        let mut dom_buf = vec![0u16; dom_len.max(1) as usize];
        let ok = unsafe {
            LookupAccountNameW(
                std::ptr::null(),
                acct_w.as_ptr(),
                sid_buf.as_mut_ptr().cast(),
                &mut sid_len,
                dom_buf.as_mut_ptr(),
                &mut dom_len,
                &mut sid_use,
            )
        };
        if ok == 0 {
            return None;
        }
        let mut sid_str_ptr = PWSTR::null();
        if unsafe { ConvertSidToStringSidW(PSID(sid_buf.as_mut_ptr().cast()), &mut sid_str_ptr) }
            .is_err()
            || sid_str_ptr.0.is_null()
        {
            return None;
        }
        let sid_str = unsafe { sid_str_ptr.to_string().ok() };
        unsafe {
            let _ = LocalFree(Some(HLOCAL(sid_str_ptr.0.cast())));
        }
        sid_str
    }

    fn query_reg_string(root: HKEY, subkey: &str, value_name: &str) -> Option<String> {
        let sub_w = to_wide_null(subkey);
        let val_w = to_wide_null(value_name);
        let mut hkey = HKEY::default();
        if unsafe { RegOpenKeyExW(root, PCWSTR(sub_w.as_ptr()), Some(0), KEY_QUERY_VALUE, &mut hkey) }
            .is_err()
        {
            return None;
        }
        let mut val_type = REG_VALUE_TYPE::default();
        let mut bytes_needed = 0u32;
        let probe = unsafe {
            RegQueryValueExW(
                hkey,
                PCWSTR(val_w.as_ptr()),
                None,
                Some(&mut val_type),
                None,
                Some(&mut bytes_needed),
            )
        };
        if probe.is_err() || bytes_needed == 0 {
            unsafe {
                let _ = RegCloseKey(hkey);
            }
            return None;
        }
        let mut buf = vec![0u8; bytes_needed as usize];
        let read_res = unsafe {
            RegQueryValueExW(
                hkey,
                PCWSTR(val_w.as_ptr()),
                None,
                Some(&mut val_type),
                Some(buf.as_mut_ptr()),
                Some(&mut bytes_needed),
            )
        };
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        if read_res.is_err() {
            return None;
        }
        let u16_len = (bytes_needed as usize) / 2;
        let mut wide = Vec::with_capacity(u16_len);
        for &[lo, hi] in buf[..u16_len * 2].as_chunks::<2>().0 {
            wide.push(u16::from_le_bytes([lo, hi]));
        }
        while wide.last() == Some(&0) {
            wide.pop();
        }
        Some(String::from_utf16_lossy(&wide))
    }

    fn query_reg_binary(root: HKEY, subkey: &str, value_name: &str) -> Option<Vec<u8>> {
        let sub_w = to_wide_null(subkey);
        let val_w = to_wide_null(value_name);
        let mut hkey = HKEY::default();
        if unsafe { RegOpenKeyExW(root, PCWSTR(sub_w.as_ptr()), Some(0), KEY_READ, &mut hkey) }
            .is_err()
        {
            return None;
        }
        let mut val_type = REG_VALUE_TYPE::default();
        let mut bytes_needed = 0u32;
        let probe = unsafe {
            RegQueryValueExW(
                hkey,
                PCWSTR(val_w.as_ptr()),
                None,
                Some(&mut val_type),
                None,
                Some(&mut bytes_needed),
            )
        };
        if probe.is_err() || bytes_needed == 0 || val_type != REG_BINARY {
            unsafe {
                let _ = RegCloseKey(hkey);
            }
            return None;
        }
        let mut buf = vec![0u8; bytes_needed as usize];
        let read_res = unsafe {
            RegQueryValueExW(
                hkey,
                PCWSTR(val_w.as_ptr()),
                None,
                Some(&mut val_type),
                Some(buf.as_mut_ptr()),
                Some(&mut bytes_needed),
            )
        };
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        if read_res.is_err() {
            return None;
        }
        buf.truncate(bytes_needed as usize);
        Some(buf)
    }

    fn set_reg_string(root: HKEY, subkey: &str, value_name: &str, data: &str) -> Result<(), AutoStartError> {
        let sub_w = to_wide_null(subkey);
        let val_w = to_wide_null(value_name);
        let data_w = to_wide_null(data);
        let mut hkey = HKEY::default();
        let err = unsafe {
            RegCreateKeyExW(
                root,
                PCWSTR(sub_w.as_ptr()),
                Some(0),
                PCWSTR::null(),
                windows::Win32::System::Registry::REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut hkey,
                None,
            )
        };
        if err.is_err() {
            return Err(AutoStartError::OsFailure(format!(
                "RegCreateKeyExW({subkey}) 失败: {err:?}"
            )));
        }
        let byte_slice =
            unsafe { std::slice::from_raw_parts(data_w.as_ptr().cast::<u8>(), data_w.len() * 2) };
        let write_err =
            unsafe { RegSetValueExW(hkey, PCWSTR(val_w.as_ptr()), Some(0), REG_SZ, Some(byte_slice)) };
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        if write_err.is_err() {
            return Err(AutoStartError::OsFailure(format!(
                "RegSetValueExW({subkey}\\{value_name}) 失败: {write_err:?}"
            )));
        }
        Ok(())
    }

    fn delete_reg_value_best_effort(root: HKEY, subkey: &str, value_name: &str) -> Result<(), AutoStartError> {
        let sub_w = to_wide_null(subkey);
        let val_w = to_wide_null(value_name);
        let mut hkey = HKEY::default();
        let open_err =
            unsafe { RegOpenKeyExW(root, PCWSTR(sub_w.as_ptr()), Some(0), KEY_SET_VALUE, &mut hkey) };
        if open_err == ERROR_FILE_NOT_FOUND || open_err == ERROR_PATH_NOT_FOUND {
            return Ok(());
        }
        if open_err.is_err() {
            return Err(AutoStartError::OsFailure(format!(
                "RegOpenKeyExW({subkey}) 失败: {open_err:?}"
            )));
        }
        let del_err = unsafe { RegDeleteValueW(hkey, PCWSTR(val_w.as_ptr())) };
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        if del_err.is_ok() || del_err == ERROR_FILE_NOT_FOUND || del_err == ERROR_PATH_NOT_FOUND {
            Ok(())
        } else {
            Err(AutoStartError::OsFailure(format!(
                "RegDeleteValueW({subkey}\\{value_name}) 失败: {del_err:?}"
            )))
        }
    }

    fn quote_arg(arg: &str) -> String {
        super::quote_win32_arg(arg)
    }

    impl AutoStartOsBackend for Win32AutoStartBackend {
        fn current_username(&self) -> String {
            let mut buf = [0u16; 257];
            let mut len = buf.len() as u32;
            let ok = unsafe { GetUserNameW(buf.as_mut_ptr(), &mut len) };
            if ok != 0 && len > 1 {
                let name = String::from_utf16_lossy(&buf[..(len as usize - 1)]);
                if !name.trim().is_empty() {
                    return name.trim().to_string();
                }
            }
            std::env::var("USERNAME").unwrap_or_else(|_| "CurrentUser".to_string())
        }

        fn resolve_user_sid_or_account(&self, target_user: Option<&str>) -> String {
            if let Some(u) = target_user.map(str::trim).filter(|s| !s.is_empty()) {
                if let Some(sid) = lookup_sid_string_for_account(u) {
                    return sid;
                }
                return u.to_string();
            }
            if let Ok(sid) = t3k_isolation::query_current_process_user_sid()
                && !sid.trim().is_empty()
            {
                return sid;
            }
            let uname = self.current_username();
            lookup_sid_string_for_account(&uname).unwrap_or(uname)
        }

        fn is_current_process_elevated(&self) -> bool {
            crate::elevation::is_current_process_elevated()
        }

        fn detect_installed_production_exe(&self) -> Option<PathBuf> {
            for (root, subkey) in [
                (
                    HKEY_LOCAL_MACHINE,
                    r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Tools3000_is1",
                ),
                (
                    HKEY_CURRENT_USER,
                    r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Tools3000_is1",
                ),
                (
                    HKEY_LOCAL_MACHINE,
                    r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\Tools3000_is1",
                ),
            ] {
                for field in ["InstallLocation", "Inno Setup: App Path"] {
                    if let Some(raw) = query_reg_string(root, subkey, field) {
                        let trimmed = raw.trim().trim_matches('"').trim_end_matches(['\\', '/']);
                        if !trimmed.is_empty() {
                            let exe = PathBuf::from(trimmed).join("Tools3000.exe");
                            if exe.is_file() {
                                return Some(exe);
                            }
                        }
                    }
                }
            }
            AutoStartPolicy::detect_installed_production_executable()
        }

        fn query_scheduled_task(
            &self,
            folder_name: &str,
            task_name: &str,
        ) -> Option<ScheduledTaskRecord> {
            let com = ScopedComGuard::init();
            if !com.ready {
                return None;
            }
            let service = connect_task_service().ok()?;
            let full_folder = format!(r"\{}", folder_name.trim_start_matches('\\'));
            let folder = unsafe { service.GetFolder(&BSTR::from(full_folder.as_str())) }.ok()?;
            let task = unsafe { folder.GetTask(&BSTR::from(task_name)) }.ok()?;

            let task_enabled = unsafe { task.Enabled() }
                .map(|v| v != VARIANT_FALSE)
                .unwrap_or(false);
            let def = unsafe { task.Definition() }.ok()?;

            // 同时校验是否存在处于启用态的 Trigger（若用户未禁用任务但禁用了所有触发器，同样不可触发）
            let mut any_trigger_enabled = false;
            let mut trigger_count = 0i32;
            if let Ok(triggers) = unsafe { def.Triggers() }
                && unsafe { triggers.Count(&mut trigger_count) }.is_ok()
                && trigger_count > 0
            {
                for idx in 1..=trigger_count {
                    if let Ok(tr) = unsafe { triggers.get_Item(idx) } {
                        let mut en = VARIANT_FALSE;
                        if unsafe { tr.Enabled(&mut en) }.is_ok() && en != VARIANT_FALSE {
                            any_trigger_enabled = true;
                            break;
                        }
                    }
                }
            } else {
                // 无法枚举触发器时不误报禁用，仅依赖 task_enabled
                any_trigger_enabled = true;
            }

            let mut run_level = TASK_RUNLEVEL_LUA;
            if let Ok(principal) = unsafe { def.Principal() } {
                let _ = unsafe { principal.RunLevel(&mut run_level) };
            }

            let mut exe_path = String::new();
            let mut arguments = String::new();
            if let Ok(actions) = unsafe { def.Actions() }
                && let Ok(action) = unsafe { actions.get_Item(1) }
                && let Ok(exec_act) = action.cast::<IExecAction>()
            {
                let mut b_path = BSTR::default();
                if unsafe { exec_act.Path(&mut b_path) }.is_ok() {
                    exe_path = String::from_utf16_lossy(&b_path);
                }
                let mut b_args = BSTR::default();
                if unsafe { exec_act.Arguments(&mut b_args) }.is_ok() {
                    arguments = String::from_utf16_lossy(&b_args);
                }
            }

            Some(ScheduledTaskRecord {
                enabled: task_enabled && (trigger_count == 0 || any_trigger_enabled),
                highest_run_level: run_level == TASK_RUNLEVEL_HIGHEST,
                exe_path,
                arguments,
            })
        }

        fn register_scheduled_task(&self, spec: &TaskRegisterSpec) -> Result<(), AutoStartError> {
            let com = ScopedComGuard::init();
            if !com.ready {
                return Err(AutoStartError::OsFailure(
                    "COM CoInitializeEx 初始化失败".to_string(),
                ));
            }
            let service = connect_task_service()?;
            let folder = get_or_create_folder(&service, &spec.folder_name)?;
            let task_def = unsafe { service.NewTask(0) }
                .map_err(|e| map_com_error("ITaskService::NewTask", &e))?;

            if let Ok(reg_info) = unsafe { task_def.RegistrationInfo() } {
                let _ = unsafe { reg_info.SetAuthor(&BSTR::from("Tools3000")) };
                let _ = unsafe {
                    reg_info.SetDescription(&BSTR::from(
                        "Tools3000 Desktop Productivity Suite AutoStart Task",
                    ))
                };
            }

            let principal = unsafe { task_def.Principal() }
                .map_err(|e| map_com_error("ITaskDefinition::Principal", &e))?;
            let _ = unsafe { principal.SetId(&BSTR::from("Author")) };
            if !spec.principal_user_id.is_empty() {
                unsafe { principal.SetUserId(&BSTR::from(spec.principal_user_id.as_str())) }
                    .map_err(|e| map_com_error("IPrincipal::SetUserId", &e))?;
            }
            unsafe { principal.SetLogonType(TASK_LOGON_INTERACTIVE_TOKEN) }
                .map_err(|e| map_com_error("IPrincipal::SetLogonType", &e))?;
            let run_level = if spec.highest_run_level {
                TASK_RUNLEVEL_HIGHEST
            } else {
                TASK_RUNLEVEL_LUA
            };
            unsafe { principal.SetRunLevel(run_level) }
                .map_err(|e| map_com_error("IPrincipal::SetRunLevel", &e))?;

            let settings = unsafe { task_def.Settings() }
                .map_err(|e| map_com_error("ITaskDefinition::Settings", &e))?;
            let _ = unsafe { settings.SetMultipleInstances(TASK_INSTANCES_IGNORE_NEW) };
            let _ = unsafe { settings.SetDisallowStartIfOnBatteries(VARIANT_FALSE) };
            let _ = unsafe { settings.SetStopIfGoingOnBatteries(VARIANT_FALSE) };
            let _ = unsafe { settings.SetAllowHardTerminate(VARIANT_FALSE) };
            let _ = unsafe { settings.SetStartWhenAvailable(VARIANT_TRUE) };
            let _ = unsafe { settings.SetRunOnlyIfNetworkAvailable(VARIANT_FALSE) };
            let _ = unsafe { settings.SetAllowDemandStart(VARIANT_TRUE) };
            let _ = unsafe { settings.SetEnabled(VARIANT_TRUE) };
            let _ = unsafe { settings.SetHidden(VARIANT_FALSE) };
            let _ = unsafe { settings.SetExecutionTimeLimit(&BSTR::from("PT0S")) };
            // Priority=5 对应 NORMAL 优先级，避免默认 7 (BELOW_NORMAL) 启动期被系统节流
            let _ = unsafe { settings.SetPriority(5) };

            let triggers = unsafe { task_def.Triggers() }
                .map_err(|e| map_com_error("ITaskDefinition::Triggers", &e))?;
            let trigger = unsafe { triggers.Create(TASK_TRIGGER_LOGON) }
                .map_err(|e| map_com_error("ITriggerCollection::Create(LOGON)", &e))?;
            let logon_trigger: ILogonTrigger = trigger
                .cast()
                .map_err(|e| map_com_error("ITrigger::cast(ILogonTrigger)", &e))?;
            let _ = unsafe { logon_trigger.SetId(&BSTR::from("LogonTrigger")) };
            let _ = unsafe { logon_trigger.SetEnabled(VARIANT_TRUE) };
            if !spec.trigger_user_id.is_empty() {
                unsafe { logon_trigger.SetUserId(&BSTR::from(spec.trigger_user_id.as_str())) }
                    .map_err(|e| map_com_error("ILogonTrigger::SetUserId", &e))?;
            }
            if !spec.delay_iso8601.is_empty() {
                let _ = unsafe { logon_trigger.SetDelay(&BSTR::from(spec.delay_iso8601.as_str())) };
            }

            let actions = unsafe { task_def.Actions() }
                .map_err(|e| map_com_error("ITaskDefinition::Actions", &e))?;
            let action = unsafe { actions.Create(TASK_ACTION_EXEC) }
                .map_err(|e| map_com_error("IActionCollection::Create(EXEC)", &e))?;
            let exec_action: IExecAction = action
                .cast()
                .map_err(|e| map_com_error("IAction::cast(IExecAction)", &e))?;
            let exe_str = spec.exe_path.display().to_string();
            unsafe { exec_action.SetPath(&BSTR::from(exe_str.as_str())) }
                .map_err(|e| map_com_error("IExecAction::SetPath", &e))?;
            if !spec.arguments.is_empty() {
                let _ = unsafe { exec_action.SetArguments(&BSTR::from(spec.arguments.as_str())) };
            }
            let wd_str = spec.working_dir.display().to_string();
            if !wd_str.is_empty() {
                let _ = unsafe { exec_action.SetWorkingDirectory(&BSTR::from(wd_str.as_str())) };
            }

            let empty = VARIANT::default();
            let sddl_var = VARIANT::from(BSTR::from(AUTOSTART_TASK_SDDL_EVERYONE_FA));
            let task_name_bstr = BSTR::from(spec.task_name.as_str());

            let reg_res = unsafe {
                folder.RegisterTaskDefinition(
                    &task_name_bstr,
                    &task_def,
                    TASK_CREATE_OR_UPDATE.0,
                    &empty,
                    &empty,
                    TASK_LOGON_INTERACTIVE_TOKEN,
                    &sddl_var,
                )
            };
            if reg_res.is_ok() {
                return Ok(());
            }

            // 若自定义 SDDL 被域策略拒绝，回退默认 SDDL 重试一次
            unsafe {
                folder.RegisterTaskDefinition(
                    &task_name_bstr,
                    &task_def,
                    TASK_CREATE_OR_UPDATE.0,
                    &empty,
                    &empty,
                    TASK_LOGON_INTERACTIVE_TOKEN,
                    &empty,
                )
            }
            .map_err(|e| map_com_error("ITaskFolder::RegisterTaskDefinition", &e))?;
            Ok(())
        }

        fn delete_scheduled_task(
            &self,
            folder_name: &str,
            task_name: &str,
        ) -> Result<bool, AutoStartError> {
            let com = ScopedComGuard::init();
            if !com.ready {
                return Err(AutoStartError::OsFailure(
                    "COM CoInitializeEx 初始化失败".to_string(),
                ));
            }
            let service = connect_task_service()?;
            let full_folder = format!(r"\{}", folder_name.trim_start_matches('\\'));
            let folder = match unsafe { service.GetFolder(&BSTR::from(full_folder.as_str())) } {
                Ok(f) => f,
                Err(e) if is_not_found_hr(e.code()) => return Ok(false),
                Err(e) => return Err(map_com_error("ITaskService::GetFolder", &e)),
            };
            match unsafe { folder.DeleteTask(&BSTR::from(task_name), 0) } {
                Ok(()) => Ok(true),
                Err(e) if is_not_found_hr(e.code()) => Ok(false),
                Err(e) => Err(map_com_error("ITaskFolder::DeleteTask", &e)),
            }
        }

        fn query_hkcu_run(&self) -> Option<HkcuRunRecord> {
            let cmd = query_reg_string(
                HKEY_CURRENT_USER,
                AUTOSTART_HKCU_RUN_SUBKEY,
                AUTOSTART_HKCU_RUN_VALUE_NAME,
            )?;
            if cmd.trim().is_empty() {
                return None;
            }
            let disabled = query_reg_binary(
                HKEY_CURRENT_USER,
                AUTOSTART_STARTUP_APPROVED_RUN_SUBKEY,
                AUTOSTART_HKCU_RUN_VALUE_NAME,
            )
            .and_then(|bytes| AutoStartPolicy::parse_startup_approved_disabled(&bytes))
            .unwrap_or(false);
            Some(HkcuRunRecord {
                command_line: cmd,
                disabled_by_startup_approved: disabled,
            })
        }

        fn set_hkcu_run(&self, command_line: &str) -> Result<(), AutoStartError> {
            set_reg_string(
                HKEY_CURRENT_USER,
                AUTOSTART_HKCU_RUN_SUBKEY,
                AUTOSTART_HKCU_RUN_VALUE_NAME,
                command_line,
            )?;
            // 清除 Windows 任务管理器「启动应用」中遗留的禁用状态位，确保用户主动重开时立即生效
            let _ = delete_reg_value_best_effort(
                HKEY_CURRENT_USER,
                AUTOSTART_STARTUP_APPROVED_RUN_SUBKEY,
                AUTOSTART_HKCU_RUN_VALUE_NAME,
            );
            Ok(())
        }

        fn delete_hkcu_run(&self) -> Result<(), AutoStartError> {
            delete_reg_value_best_effort(
                HKEY_CURRENT_USER,
                AUTOSTART_HKCU_RUN_SUBKEY,
                AUTOSTART_HKCU_RUN_VALUE_NAME,
            )?;
            let _ = delete_reg_value_best_effort(
                HKEY_CURRENT_USER,
                AUTOSTART_STARTUP_APPROVED_RUN_SUBKEY,
                AUTOSTART_HKCU_RUN_VALUE_NAME,
            );
            Ok(())
        }

        fn run_elevated_autostart_helper(
            &self,
            exe_path: &Path,
            args: &[&str],
        ) -> Result<(), AutoStartError> {
            let params = args
                .iter()
                .map(|a| quote_arg(a))
                .collect::<Vec<_>>()
                .join(" ");
            let verb_w = to_wide_null("runas");
            let file_w = to_wide_null(&exe_path.display().to_string());
            let params_w = to_wide_null(&params);
            let dir_w = exe_path
                .parent()
                .map(|p| to_wide_null(&p.display().to_string()))
                .unwrap_or_else(|| vec![0]);

            let mut sei = SHELLEXECUTEINFOW {
                cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
                fMask: SEE_MASK_NOCLOSEPROCESS,
                hwnd: HWND::default(),
                lpVerb: PCWSTR(verb_w.as_ptr()),
                lpFile: PCWSTR(file_w.as_ptr()),
                lpParameters: PCWSTR(params_w.as_ptr()),
                lpDirectory: PCWSTR(dir_w.as_ptr()),
                nShow: SW_HIDE.0,
                ..Default::default()
            };

            if unsafe { ShellExecuteExW(&mut sei) }.is_err() {
                let err = unsafe { GetLastError() };
                if err == ERROR_CANCELLED {
                    return Err(AutoStartError::ElevationCancelled);
                }
                return Err(AutoStartError::OsFailure(format!(
                    "ShellExecuteExW(runas) 启动自启动辅助命令失败 (win32Error={})",
                    err.0
                )));
            }

            if sei.hProcess.is_invalid() || sei.hProcess.0.is_null() {
                return Err(AutoStartError::OsFailure(
                    "ShellExecuteExW(runas) 未返回有效进程句柄".to_string(),
                ));
            }

            let wait_res = unsafe { WaitForSingleObject(sei.hProcess, ELEVATED_HELPER_WAIT_MS) };
            let mut exit_code = 1u32;
            let got_code = unsafe { GetExitCodeProcess(sei.hProcess, &mut exit_code) }.is_ok();
            unsafe {
                let _ = CloseHandle(sei.hProcess);
            }
            if wait_res != WAIT_OBJECT_0 {
                return Err(AutoStartError::OsFailure(
                    "等待管理员自启动辅助进程超时".to_string(),
                ));
            }
            if !got_code || exit_code != 0 {
                return Err(AutoStartError::OsFailure(format!(
                    "管理员自启动辅助进程执行失败 (exitCode={exit_code})"
                )));
            }
            Ok(())
        }
    }
}

#[cfg(not(windows))]
impl AutoStartOsBackend for Win32AutoStartBackend {
    fn current_username(&self) -> String {
        std::env::var("USER").unwrap_or_else(|_| "CurrentUser".to_string())
    }
    fn resolve_user_sid_or_account(&self, target_user: Option<&str>) -> String {
        target_user
            .map(str::to_string)
            .unwrap_or_else(|| self.current_username())
    }
    fn is_current_process_elevated(&self) -> bool {
        false
    }
    fn detect_installed_production_exe(&self) -> Option<PathBuf> {
        None
    }
    fn query_scheduled_task(&self, _: &str, _: &str) -> Option<ScheduledTaskRecord> {
        None
    }
    fn register_scheduled_task(&self, _: &TaskRegisterSpec) -> Result<(), AutoStartError> {
        Err(AutoStartError::OsFailure("unsupported OS".to_string()))
    }
    fn delete_scheduled_task(&self, _: &str, _: &str) -> Result<bool, AutoStartError> {
        Ok(false)
    }
    fn query_hkcu_run(&self) -> Option<HkcuRunRecord> {
        None
    }
    fn set_hkcu_run(&self, _: &str) -> Result<(), AutoStartError> {
        Err(AutoStartError::OsFailure("unsupported OS".to_string()))
    }
    fn delete_hkcu_run(&self) -> Result<(), AutoStartError> {
        Ok(())
    }
    fn run_elevated_autostart_helper(&self, _: &Path, _: &[&str]) -> Result<(), AutoStartError> {
        Err(AutoStartError::OsFailure("unsupported OS".to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct MockState {
        username: String,
        sid: String,
        elevated: bool,
        installed_prod: Option<PathBuf>,
        task: Option<ScheduledTaskRecord>,
        last_registered_spec: Option<TaskRegisterSpec>,
        hkcu_run: Option<HkcuRunRecord>,
        deny_task_delete_when_unelevated: bool,
        uac_helper_result: Result<(), AutoStartError>,
        uac_helper_calls: Vec<Vec<String>>,
    }

    struct MockBackend {
        state: Mutex<MockState>,
    }

    impl MockBackend {
        fn new(elevated: bool) -> Self {
            Self {
                state: Mutex::new(MockState {
                    username: "Alice".to_string(),
                    sid: "S-1-5-21-1000-2000-3000-1001".to_string(),
                    elevated,
                    installed_prod: None,
                    task: None,
                    last_registered_spec: None,
                    hkcu_run: None,
                    deny_task_delete_when_unelevated: false,
                    uac_helper_result: Ok(()),
                    uac_helper_calls: Vec::new(),
                }),
            }
        }
    }

    impl AutoStartOsBackend for MockBackend {
        fn current_username(&self) -> String {
            self.state.lock().unwrap().username.clone()
        }
        fn resolve_user_sid_or_account(&self, target_user: Option<&str>) -> String {
            match target_user {
                Some(u) if !u.trim().is_empty() => format!("SID({u})"),
                _ => self.state.lock().unwrap().sid.clone(),
            }
        }
        fn is_current_process_elevated(&self) -> bool {
            self.state.lock().unwrap().elevated
        }
        fn detect_installed_production_exe(&self) -> Option<PathBuf> {
            self.state.lock().unwrap().installed_prod.clone()
        }
        fn query_scheduled_task(&self, _: &str, _: &str) -> Option<ScheduledTaskRecord> {
            self.state.lock().unwrap().task.clone()
        }
        fn register_scheduled_task(&self, spec: &TaskRegisterSpec) -> Result<(), AutoStartError> {
            let mut g = self.state.lock().unwrap();
            g.task = Some(ScheduledTaskRecord {
                enabled: true,
                highest_run_level: spec.highest_run_level,
                exe_path: spec.exe_path.display().to_string(),
                arguments: spec.arguments.clone(),
            });
            g.last_registered_spec = Some(spec.clone());
            Ok(())
        }
        fn delete_scheduled_task(&self, _: &str, _: &str) -> Result<bool, AutoStartError> {
            let mut g = self.state.lock().unwrap();
            if g.task.is_none() {
                return Ok(false);
            }
            if !g.elevated && g.deny_task_delete_when_unelevated {
                return Err(AutoStartError::AccessDenied("Access denied".to_string()));
            }
            g.task = None;
            Ok(true)
        }
        fn query_hkcu_run(&self) -> Option<HkcuRunRecord> {
            self.state.lock().unwrap().hkcu_run.clone()
        }
        fn set_hkcu_run(&self, command_line: &str) -> Result<(), AutoStartError> {
            let mut g = self.state.lock().unwrap();
            g.hkcu_run = Some(HkcuRunRecord {
                command_line: command_line.to_string(),
                disabled_by_startup_approved: false,
            });
            Ok(())
        }
        fn delete_hkcu_run(&self) -> Result<(), AutoStartError> {
            self.state.lock().unwrap().hkcu_run = None;
            Ok(())
        }
        fn run_elevated_autostart_helper(
            &self,
            exe_path: &Path,
            args: &[&str],
        ) -> Result<(), AutoStartError> {
            let mut g = self.state.lock().unwrap();
            g.uac_helper_calls
                .push(args.iter().map(|s| (*s).to_string()).collect());
            if let Err(e) = &g.uac_helper_result {
                return Err(e.clone());
            }
            if args.contains(&"--register-autostart") {
                g.task = Some(ScheduledTaskRecord {
                    enabled: true,
                    highest_run_level: true,
                    exe_path: exe_path.display().to_string(),
                    arguments: "--autostart".to_string(),
                });
            } else if args.contains(&"--unregister-autostart") {
                g.task = None;
            }
            Ok(())
        }
    }

    #[test]
    fn evaluates_all_five_os_health_states_accurately() {
        let exe = Path::new(r"C:\Program Files\Tools3000\Tools3000.exe");
        let mock = MockBackend::new(true);

        // 1. Inactive
        let s0 = evaluate_autostart_status(&mock, exe, true, None);
        assert!(!s0.enabled);
        assert_eq!(s0.health, AutoStartHealthState::Inactive);

        // 2. Active (Task Scheduler Highest)
        mock.state.lock().unwrap().task = Some(ScheduledTaskRecord {
            enabled: true,
            highest_run_level: true,
            exe_path: exe.display().to_string(),
            arguments: "--autostart".to_string(),
        });
        let s1 = evaluate_autostart_status(&mock, exe, true, None);
        assert!(s1.enabled);
        assert_eq!(s1.health, AutoStartHealthState::Active);
        assert_eq!(s1.channel, AutoStartChannel::TaskSchedulerHighest);

        // 3. DisabledByOs (Task Scheduler disabled manually)
        mock.state.lock().unwrap().task.as_mut().unwrap().enabled = false;
        let s2 = evaluate_autostart_status(&mock, exe, true, None);
        assert!(!s2.enabled);
        assert!(s2.disabled_by_os);
        assert_eq!(s2.health, AutoStartHealthState::DisabledByOs);

        // 4. DisabledByOs (HKCU Run + StartupApproved disabled)
        mock.state.lock().unwrap().task = None;
        mock.state.lock().unwrap().hkcu_run = Some(HkcuRunRecord {
            command_line: format!("\"{}\" --autostart --no-elevate", exe.display()),
            disabled_by_startup_approved: true,
        });
        let s3 = evaluate_autostart_status(&mock, exe, false, None);
        assert!(!s3.enabled);
        assert!(s3.disabled_by_os);
        assert_eq!(s3.health, AutoStartHealthState::DisabledByOs);

        // 5. PrivilegeMismatch (HKCU Run enabled while want_admin=true)
        mock.state
            .lock()
            .unwrap()
            .hkcu_run
            .as_mut()
            .unwrap()
            .disabled_by_startup_approved = false;
        let s4 = evaluate_autostart_status(&mock, exe, true, None);
        assert!(s4.enabled);
        assert!(s4.privilege_mismatch);
        assert_eq!(s4.health, AutoStartHealthState::PrivilegeMismatch);

        // 6. PathStale (portable moved to a different folder)
        mock.state.lock().unwrap().hkcu_run = Some(HkcuRunRecord {
            command_line: r#""D:\OldFolder\Tools3000.exe" --autostart --no-elevate"#.to_string(),
            disabled_by_startup_approved: false,
        });
        let s5 = evaluate_autostart_status(&mock, exe, false, None);
        assert!(s5.enabled);
        assert!(s5.path_mismatch);
        assert_eq!(s5.health, AutoStartHealthState::PathStale);
    }

    #[test]
    fn direct_backend_logic_enforces_exclusive_dual_channel_and_honest_uac_errors() {
        // 注意：cfg!(test) 下 apply_autostart_with_backend 会自动命中沙箱保护；
        // 这里通过显式断言核心策略模块及独立测试辅助验证非沙箱分支行为。
        let exe = Path::new(r"C:\Program Files\Tools3000\Tools3000.exe");
        let mock = MockBackend::new(true);

        // 1. 沙箱熔断必须生效，绝不污染宿主机
        let sandbox_res = apply_autostart_with_backend(
            &mock,
            true,
            exe,
            PROD_NAMESPACE_PREFIX,
            false,
            true,
            true,
            None,
        )
        .unwrap();
        assert!(!sandbox_res.applied_to_os);
        assert_eq!(sandbox_res.mode, "sandbox_skipped");
        assert!(mock.state.lock().unwrap().task.is_none());

        // 2. 验证 TaskRegisterSpec 的关键属性规范（PT3S / WorkingDirectory / SID / --autostart）
        let spec = TaskRegisterSpec {
            folder_name: AUTOSTART_TASK_FOLDER_NAME.to_string(),
            task_name: AutoStartPolicy::task_name_for_user("Alice"),
            principal_user_id: mock.resolve_user_sid_or_account(None),
            trigger_user_id: mock.resolve_user_sid_or_account(None),
            exe_path: exe.to_path_buf(),
            working_dir: exe.parent().unwrap().to_path_buf(),
            arguments: AutoStartPolicy::build_autostart_arguments(true).to_string(),
            highest_run_level: true,
            delay_iso8601: AUTOSTART_LOGON_DELAY_ISO8601.to_string(),
        };
        mock.register_scheduled_task(&spec).unwrap();
        let saved = mock
            .state
            .lock()
            .unwrap()
            .last_registered_spec
            .clone()
            .unwrap();
        assert_eq!(saved.delay_iso8601, "PT3S");
        assert_eq!(saved.arguments, "--autostart");
        assert_eq!(saved.working_dir, Path::new(r"C:\Program Files\Tools3000"));
        assert!(saved.principal_user_id.starts_with("S-1-5-21-"));

        // 3. 普通权限下删除受保护任务且用户取消 UAC 必须诚实报错，绝不静默假关
        {
            let mut g = mock.state.lock().unwrap();
            g.elevated = false;
            g.deny_task_delete_when_unelevated = true;
            g.uac_helper_result = Err(AutoStartError::ElevationCancelled);
        }
        let err = clear_scheduled_task_with_optional_elevation(
            &mock,
            exe,
            &AutoStartPolicy::task_name_for_user("Alice"),
            true,
            None,
        )
        .unwrap_err();
        assert_eq!(err, AutoStartError::ElevationCancelled);
        assert!(mock.state.lock().unwrap().task.is_some());
    }

    #[test]
    fn full_dual_channel_lifecycle_uac_fallback_and_startup_reconcile() {
        let exe = Path::new(r"C:\Program Files\Tools3000\Tools3000.exe");
        let mock = MockBackend::new(true);

        // 1. 管理员开启自启：写 HighestAvailable 计划任务 (PT3S + SID + WorkingDir) 并清 HKCU Run
        mock.state.lock().unwrap().hkcu_run = Some(HkcuRunRecord {
            command_line: r#""C:\Old\Tools3000.exe" --minimized"#.to_string(),
            disabled_by_startup_approved: true,
        });
        let r_admin = apply_autostart_core(&mock, true, exe, false, true, true, None).unwrap();
        assert!(r_admin.applied_to_os);
        assert_eq!(r_admin.mode, "scheduled_task_highest");
        assert!(mock.state.lock().unwrap().hkcu_run.is_none());
        let reg_spec = mock.state.lock().unwrap().last_registered_spec.clone().unwrap();
        assert_eq!(reg_spec.delay_iso8601, "PT3S");
        assert_eq!(reg_spec.arguments, "--autostart");
        assert_eq!(reg_spec.working_dir, Path::new(r"C:\Program Files\Tools3000"));
        assert!(reg_spec.highest_run_level);

        // 2. 切换普通权限模式：删除计划任务并写 HKCU Run (--autostart --no-elevate)
        let r_std = apply_autostart_core(&mock, true, exe, false, false, true, None).unwrap();
        assert_eq!(r_std.mode, "hkcu_run");
        assert!(mock.state.lock().unwrap().task.is_none());
        assert_eq!(
            mock.state.lock().unwrap().hkcu_run.as_ref().unwrap().command_line,
            r#""C:\Program Files\Tools3000\Tools3000.exe" --autostart --no-elevate"#
        );

        // 3. 启动期权限接力：在普通权限开启自启后，用户提权重启进入 High-IL，零二次 UAC 自动升级回 Task Scheduler
        let rec_upgrade =
            reconcile_autostart_core(&mock, exe, false, Some(true), true);
        assert_eq!(rec_upgrade, StartupReconcileOutcome::UpgradedPrivilegeChannel);
        assert!(mock.state.lock().unwrap().task.is_some());
        assert!(mock.state.lock().unwrap().hkcu_run.is_none());

        // 4. 用户在任务计划程序手动禁用 -> 启动期严格尊重用户主权，绝不偷偷复活
        mock.state.lock().unwrap().task.as_mut().unwrap().enabled = false;
        let rec_disabled =
            reconcile_autostart_core(&mock, exe, false, Some(true), true);
        assert_eq!(rec_disabled, StartupReconcileOutcome::RespectedOsDisabled);
        assert!(!mock.state.lock().unwrap().task.as_ref().unwrap().enabled);

        // 5. 便携版搬家路径漂移 -> 启动期自动修复路径
        mock.state.lock().unwrap().task = None;
        mock.state.lock().unwrap().hkcu_run = Some(HkcuRunRecord {
            command_line: r#""D:\OldPortable\Tools3000.exe" --autostart --no-elevate"#.to_string(),
            disabled_by_startup_approved: false,
        });
        let new_portable = Path::new(r"E:\Apps\Tools3000\Tools3000.exe");
        let rec_path =
            reconcile_autostart_core(&mock, new_portable, false, Some(true), false);
        assert_eq!(rec_path, StartupReconcileOutcome::RepairedStalePath);
        assert_eq!(
            mock.state.lock().unwrap().hkcu_run.as_ref().unwrap().command_line,
            r#""E:\Apps\Tools3000\Tools3000.exe" --autostart --no-elevate"#
        );

        // 6. 普通权限下请求开启管理员自启 -> 绝不静默降级 HKCU Run，必须走提权辅助并在取消 UAC 时诚实报错
        {
            let mut g = mock.state.lock().unwrap();
            g.elevated = false;
            g.task = None;
            g.hkcu_run = None;
            g.uac_helper_result = Err(AutoStartError::ElevationCancelled);
        }
        let err_uac =
            apply_autostart_core(&mock, true, exe, false, true, true, None).unwrap_err();
        assert_eq!(err_uac, AutoStartError::ElevationCancelled);
        assert!(mock.state.lock().unwrap().hkcu_run.is_none());

        // 7. 开发目录且本机无正式版 -> 明确报错 BlockedNonProduction，绝不假装成功
        let dev_exe = Path::new(r"C:\repo\Tools3000\target\debug\Tools3000.exe");
        let err_dev =
            apply_autostart_core(&mock, true, dev_exe, false, false, true, None).unwrap_err();
        assert!(matches!(err_dev, AutoStartError::BlockedNonProduction(_)));
    }

    #[cfg(windows)]
    #[test]
    fn win32_backend_readonly_com_and_registry_probes_succeed_without_mutation() {
        let backend = win32_backend();
        let username = backend.current_username();
        assert!(!username.trim().is_empty());

        let sid = backend.resolve_user_sid_or_account(None);
        assert!(
            sid.starts_with("S-1-"),
            "预期解析出当前用户真实 Windows SID，实际: {sid}"
        );

        let sid_by_name = backend.resolve_user_sid_or_account(Some(&username));
        assert_eq!(sid_by_name, sid);

        // 纯只读探测：验证真实 Task Scheduler 2.0 COM 连接与 Registry 查询均无崩溃且可返回确定结果
        let nonexistent = backend.query_scheduled_task(
            AUTOSTART_TASK_FOLDER_NAME,
            "__t3k_nonexistent_probe_task_never_created__",
        );
        assert!(nonexistent.is_none());

        let _ = backend.query_scheduled_task(
            AUTOSTART_TASK_FOLDER_NAME,
            &AutoStartPolicy::task_name_for_user(&username),
        );
        let _ = backend.query_hkcu_run();
    }

    #[test]
    fn target_user_validation_and_win32_arg_quoting_handle_separators_and_trailing_backslashes() {
        assert_eq!(sanitize_target_username_leaf("alice"), Some("alice"));
        assert_eq!(sanitize_target_username_leaf(r"CORP\alice"), Some("alice"));
        assert_eq!(sanitize_target_username_leaf(r"alice/../../evil"), None);
        assert_eq!(sanitize_target_username_leaf(r"CORP\.."), None);
        assert_eq!(sanitize_target_username_leaf(r"A\B\C"), None);
        assert_eq!(sanitize_target_username_leaf(r"alice:stream"), None);
        assert_eq!(sanitize_target_username_leaf("alice."), None);

        let fallback = Path::new(r"C:\Fallback\Tools3000");
        assert_eq!(
            resolve_data_dir_for_target_user(r"alice/../../Windows", fallback, "Tools3000"),
            fallback
        );
        assert_eq!(
            resolve_data_dir_for_target_user(r"DOMAIN\..", fallback, "Tools3000"),
            fallback
        );

        assert_eq!(quote_win32_arg("--autostart"), "--autostart");
        assert_eq!(
            quote_win32_arg(r"C:\Program Files\Tools3000\"),
            r#""C:\Program Files\Tools3000\\""#
        );
        assert_eq!(
            quote_win32_arg(r#"foo\"bar baz"#),
            r#""foo\\\"bar baz""#
        );
        assert_eq!(quote_win32_arg(""), r#""""#);
    }
}
