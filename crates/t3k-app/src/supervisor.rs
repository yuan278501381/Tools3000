//! 方案 A+ 5 物理隔离域进程监督、假死探活自愈 (`HungHostRecoveryPolicy`) 与前台移交策略 (`supervisor.rs`)。
//!
//! 隔离域架构红线：
//! - 域 1 (`CoreHost`)：当前 `Tools3000.exe` 极稳常驻轻核（0 重型图形/FFmpeg/ONNX 依赖）；
//! - 域 2 (`Domain2MainGpui`)：`Tools3000_GpuiHost.exe --role main`（Medium-IL，惰性启动，闲置可归 0 MB）；
//! - 域 3a (`Domain3ClipboardGpui`)：`Tools3000_GpuiHost.exe --role clipboard`（Medium-IL，独立进程零阻塞）；
//! - 域 3b (`Domain3WindowKit`)：已并入 P3 `Tools3000_Overlay.exe`（默认 0 进程，仅启用窗口管理子开关或视觉浮层时按需拉起，30s 崩溃熔断 + `--managed`/双工 `_c2h`/`_h2c` 管道接线）；
//! - 域 4 (`Domain4MediaWorker`)：`Tools3000_Worker.exe --worker=<mode>`（按需生灭，硬崩 0 连坐主内核）；
//! - 域 5 (`Domain5SearchService`)：`Tools3000_Service.exe`（严守 `DEMAND_START` 红线，仅显式搜索触发）。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_config::ConfigStore;
use t3k_ipc::{
    DuplexPipeHostSession, DuplexPipeNames, FrameLimit, HostEnvelope, MessageBridge,
    OutboundPriority,
};
use crate::window_manager_ctrl::lifecycle::{
    CrashRecoveryDecision, WindowKitController, WindowKitDesiredAction, WindowKitFeatures,
};
use t3k_isolation::{
    RuntimeNamespace, build_current_user_pipe_sddl, build_medium_il_demoted_token,
    probe_current_session_identity,
};
use t3k_logging::{t3k_info, t3k_warn};
use t3k_search::{
    DemandStartDecision, SearchLifecycleTrigger, ViewportFilterOptions,
    evaluate_demand_start_guard,
};
use t3k_system::ProcessShutdownCoordinator;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_SUCCESS, ERROR_TIMEOUT, GetLastError, HANDLE, HWND, LPARAM, SetLastError,
    WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, PROCESS_INFORMATION, STARTUPINFOW,
    TerminateProcess, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, EnumWindows, GW_OWNER, GWL_STYLE, GetClassNameW, GetParent,
    GetWindow, GetWindowLongPtrW, GetWindowThreadProcessId, IsHungAppWindow, IsWindow,
    SMTO_ABORTIFHUNG, SMTO_BLOCK, SendMessageTimeoutW, WM_NULL, WS_CHILD,
};
use windows::core::BOOL;

use crate::constants::{
    EXE_GPUI_HOST, EXE_OVERLAY_HOST, EXE_SEARCH_SERVICE, EXE_WORKER,
    FOREGROUND_GRANT_HOST_COMMANDS, FOREGROUND_GRANT_HOST_EVENTS,
    HUNG_HOST_PROBE_TIMEOUT_MS, HUNG_HOST_RECOVERY_COOLDOWN_MS, HUNG_HOST_STARTUP_GRACE_MS,
    SYSTEM_AUXILIARY_WINDOW_CLASSES,
};
use crate::managed_registry::{ManagedChildRegistry, ResidentRole};

/// 仅对交互式窗口显隐指令执行假死探活（与 C++ `HungHostRecoveryPolicy.h` 100% 保持单一事实源）。
#[inline]
pub fn is_interactive_window_reveal_command(method: &str) -> bool {
    matches!(method, "show" | "toggle" | "focusSearch")
}

/// 纯策略判定：向 GPUI 宿主发送该命令前是否需提前调用 `AllowSetForegroundWindow(hostPid)`。
#[inline]
pub fn should_grant_foreground_for_host_command(method: &str) -> bool {
    FOREGROUND_GRANT_HOST_COMMANDS.contains(&method)
}

/// 纯策略判定（含载荷感知）：无焦点呼出（如剪贴板 `preserveFocus=true` 的 `show`）绝不授权抢焦。
pub fn should_grant_foreground_for_host_command_payload(method: &str, payload: &Value) -> bool {
    if !should_grant_foreground_for_host_command(method) {
        return false;
    }
    let preserve_focus = payload
        .get("preserveFocus")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    !preserve_focus
}

/// 纯策略判定：向 GPUI 宿主推送该事件前是否需提前调用 `AllowSetForegroundWindow(hostPid)`。
#[inline]
pub fn should_grant_foreground_for_host_event(method: &str) -> bool {
    FOREGROUND_GRANT_HOST_EVENTS.contains(&method)
}

/// 跨进程前台激活权移交：按载荷策略判定后，仅在允许获焦且存在有效 PID 时调用 `AllowSetForegroundWindow`。
pub fn grant_foreground_if_allowed(host_pid: u32, method: &str, payload: &Value) -> bool {
    if host_pid == 0 || !should_grant_foreground_for_host_command_payload(method, payload) {
        return false;
    }
    unsafe { AllowSetForegroundWindow(host_pid).is_ok() }
}

/// 假死自愈纯策略状态机（100% 移植 `HungHostRecoveryPolicy.h`，零 Win32 句柄依赖，确定性可测）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HungHostRecoveryPolicy {
    startup_grace_ms: u64,
    recovery_cooldown_ms: u64,
    last_recovery_tick_ms: u64,
    has_recovered_once: bool,
}

impl Default for HungHostRecoveryPolicy {
    fn default() -> Self {
        Self::new(HUNG_HOST_STARTUP_GRACE_MS, HUNG_HOST_RECOVERY_COOLDOWN_MS)
    }
}

impl HungHostRecoveryPolicy {
    pub const fn new(startup_grace_ms: u64, recovery_cooldown_ms: u64) -> Self {
        Self {
            startup_grace_ms,
            recovery_cooldown_ms,
            last_recovery_tick_ms: 0,
            has_recovered_once: false,
        }
    }

    /// 判定当前是否满足探活条件：已连接、记录有效建连时刻且已度过启动宽限期（默认 3000ms）。
    pub const fn can_probe_now(
        &self,
        connected: bool,
        connected_since_tick_ms: u64,
        now_ms: u64,
    ) -> bool {
        if !connected || connected_since_tick_ms == 0 || now_ms < connected_since_tick_ms {
            return false;
        }
        now_ms - connected_since_tick_ms >= self.startup_grace_ms
    }

    /// 判定当前是否通过冷却节流（默认 15000ms 内最多自愈 1 次，防重启风暴）。
    pub const fn should_attempt_recovery(&self, now_ms: u64) -> bool {
        if !self.has_recovered_once {
            return true;
        }
        if now_ms < self.last_recovery_tick_ms {
            return false;
        }
        now_ms - self.last_recovery_tick_ms >= self.recovery_cooldown_ms
    }

    /// 记录一次已触发的假死回收自愈时刻。
    pub fn record_recovery_attempt(&mut self, now_ms: u64) {
        self.last_recovery_tick_ms = now_ms;
        self.has_recovered_once = true;
    }

    /// 复位冷却状态（仅在宿主客户端彻底停机时调用；自愈回收期间禁止复位）。
    pub fn reset(&mut self) {
        self.last_recovery_tick_ms = 0;
        self.has_recovered_once = false;
    }

    pub const fn startup_grace_ms(&self) -> u64 {
        self.startup_grace_ms
    }

    pub const fn recovery_cooldown_ms(&self) -> u64 {
        self.recovery_cooldown_ms
    }

    pub const fn has_recovered_once(&self) -> bool {
        self.has_recovered_once
    }

    pub const fn last_recovery_tick_ms(&self) -> u64 {
        self.last_recovery_tick_ms
    }
}

/// 依赖倒置假死探测后端（生产实现走 2 阶段 Win32 实锤探活，单测可注入模拟结果）。
pub trait HungWindowProber: Send + Sync {
    fn is_process_top_window_hung(&self, pid: u32, probe_timeout_ms: u32) -> bool;
}

/// 生产级 Win32 两阶段零阻塞假死实锤探测器：
/// - 阶段 1：0ms 纯内核态 `IsHungAppWindow(hwnd)` 快检，健康窗口 0 跨进程消息；
/// - 阶段 2：仅当阶段 1 返回 TRUE 时，追加 `SendMessageTimeoutW(WM_NULL, SMTO_ABORTIFHUNG | SMTO_BLOCK, 150ms)` 实锤。
#[derive(Debug, Default)]
pub struct Win32HungWindowProber;

impl HungWindowProber for Win32HungWindowProber {
    fn is_process_top_window_hung(&self, pid: u32, probe_timeout_ms: u32) -> bool {
        probe_process_has_hung_top_window(pid, probe_timeout_ms)
    }
}

struct HungProbeContext {
    target_pid: u32,
    probe_timeout_ms: u32,
    found_hung: bool,
}

fn is_system_auxiliary_window_class(hwnd: HWND) -> bool {
    let mut buf = [0u16; 64];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        return false;
    }
    let name = String::from_utf16_lossy(&buf[..len as usize]);
    SYSTEM_AUXILIARY_WINDOW_CLASSES.contains(&name.as_str())
}

unsafe extern "system" fn enum_hung_top_window_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = unsafe { &mut *(lparam.0 as *mut HungProbeContext) };
    if ctx.found_hung {
        return BOOL(0);
    }

    let mut wnd_pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut wnd_pid));
    }
    if wnd_pid != ctx.target_pid {
        return BOOL(1);
    }

    // 跳过子窗、被拥有的辅助弹窗及系统自动挂载的 IME 隐形窗
    if unsafe { GetParent(hwnd) }.is_ok_and(|p| !p.0.is_null()) {
        return BOOL(1);
    }
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
    if (style & WS_CHILD.0) != 0 {
        return BOOL(1);
    }
    if unsafe { GetWindow(hwnd, GW_OWNER) }.is_ok_and(|o| !o.0.is_null()) {
        return BOOL(1);
    }
    if is_system_auxiliary_window_class(hwnd) || !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        return BOOL(1);
    }

    // 阶段 1：0ms 纯内核态快检；健康窗口直接跳过
    if !unsafe { IsHungAppWindow(hwnd) }.as_bool() {
        return BOOL(1);
    }

    // 阶段 2：150ms 二次实锤，杜绝刚恢复响应或正在销毁的窗口被误杀
    let mut probe_res: usize = 0;
    unsafe { SetLastError(ERROR_SUCCESS) };
    let responded = unsafe {
        SendMessageTimeoutW(
            hwnd,
            WM_NULL,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            ctx.probe_timeout_ms,
            Some(&mut probe_res),
        )
    };
    if responded.0 == 0 {
        let err = unsafe { GetLastError() };
        if (err == ERROR_TIMEOUT || err == ERROR_SUCCESS) && unsafe { IsWindow(Some(hwnd)) }.as_bool()
        {
            ctx.found_hung = true;
            return BOOL(0);
        }
    }
    BOOL(1)
}

/// 探测指定 PID 的顶层主窗口是否实锤假死（常态健康窗口仅 0ms `IsHungAppWindow` 快检）。
pub fn probe_process_has_hung_top_window(pid: u32, probe_timeout_ms: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let mut ctx = HungProbeContext {
        target_pid: pid,
        probe_timeout_ms: if probe_timeout_ms > 0 {
            probe_timeout_ms
        } else {
            HUNG_HOST_PROBE_TIMEOUT_MS
        },
        found_hung: false,
    };
    let _ = unsafe {
        EnumWindows(
            Some(enum_hung_top_window_proc),
            LPARAM((&mut ctx as *mut HungProbeContext) as isize),
        )
    };
    ctx.found_hung
}

/// 方案 A+ 受主内核托管的 5 个独立隔离域子进程标识。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SupervisedDomain {
    /// 域 2：`Tools3000_GpuiHost.exe --role main`（Medium-IL，闲置可归 0 MB）
    Domain2MainGpui,
    /// 域 3a：`Tools3000_GpuiHost.exe --role clipboard`（Medium-IL，独立进程零阻塞）
    Domain3ClipboardGpui,
    /// 域 3b：`Tools3000_Overlay.exe`（承载原 WindowKit 5 窗与全部 P3 视觉浮层，按需启动，30s 崩溃熔断）
    Domain3WindowKit,
    /// 域 4：`Tools3000_Worker.exe --worker=<mode>`（按需生灭，硬崩 0 连坐主内核）
    Domain4MediaWorker,
    /// 域 5：`Tools3000_Service.exe`（严守 `DEMAND_START` 红线，仅显式搜索触发）
    Domain5SearchService,
}

impl SupervisedDomain {
    pub const ALL: [Self; 5] = [
        Self::Domain2MainGpui,
        Self::Domain3ClipboardGpui,
        Self::Domain3WindowKit,
        Self::Domain4MediaWorker,
        Self::Domain5SearchService,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Domain2MainGpui => "domain2_main_gpui",
            Self::Domain3ClipboardGpui => "domain3_clipboard_gpui",
            Self::Domain3WindowKit => "domain3_window_kit",
            Self::Domain4MediaWorker => "domain4_media_worker",
            Self::Domain5SearchService => "domain5_search_service",
        }
    }

    pub const fn executable_name(self) -> &'static str {
        match self {
            Self::Domain2MainGpui | Self::Domain3ClipboardGpui => EXE_GPUI_HOST,
            Self::Domain3WindowKit => EXE_OVERLAY_HOST,
            Self::Domain4MediaWorker => EXE_WORKER,
            Self::Domain5SearchService => EXE_SEARCH_SERVICE,
        }
    }

    pub const fn overlay_executable_name() -> &'static str {
        EXE_OVERLAY_HOST
    }

    pub const fn requires_medium_il(self) -> bool {
        matches!(
            self,
            Self::Domain2MainGpui
                | Self::Domain3ClipboardGpui
                | Self::Domain3WindowKit
                | Self::Domain4MediaWorker
        )
    }
}

/// 隔离域运行状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DomainRuntimeState {
    /// 惰性未启动（冷启动默认态，0 进程 0 内存）。
    Dormant,
    /// 运行中。
    Running,
    /// 熔断降级（例如 WindowKit 30s 内意外退出 > 2 次）。
    CircuitBreakerOpen,
}

/// 子进程启动规格（由监督器生成，交由依赖倒置 `ProcessSpawner` 执行）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChildLaunchSpec {
    pub domain: SupervisedDomain,
    pub executable: PathBuf,
    pub args: Vec<String>,
    pub namespace_prefix: String,
    pub data_dir: PathBuf,
    pub allow_scm_service: bool,
    pub pipe_prefix: Option<String>,
    pub parent_pid: u32,
    pub app_dir: PathBuf,
    pub medium_il: bool,
}

/// 依赖倒置子进程拉起/终结后端（默认走 `Win32ProcessSpawner`，单测可注入内存模拟实现）。
pub trait ProcessSpawner: Send + Sync {
    fn spawn(&self, spec: &ChildLaunchSpec) -> Result<u32, String>;
    fn terminate(&self, domain: SupervisedDomain, pid: u32) -> bool;
}

#[cfg(windows)]
#[link(name = "advapi32")]
unsafe extern "system" {
    fn CreateProcessAsUserW(
        hToken: HANDLE,
        lpApplicationName: *const u16,
        lpCommandLine: *mut u16,
        lpProcessAttributes: *const core::ffi::c_void,
        lpThreadAttributes: *const core::ffi::c_void,
        bInheritHandles: i32,
        dwCreationFlags: u32,
        lpEnvironment: *const core::ffi::c_void,
        lpCurrentDirectory: *const u16,
        lpStartupInfo: *const STARTUPINFOW,
        lpProcessInformation: *mut PROCESS_INFORMATION,
    ) -> i32;
}

enum SpawnedChildHandle {
    Std(Child),
    Win32(HANDLE),
}

// Win32 进程句柄仅作托管存续、Wait 与 Terminate/CloseHandle
unsafe impl Send for SpawnedChildHandle {}

impl Drop for SpawnedChildHandle {
    fn drop(&mut self) {
        if let Self::Win32(h) = self
            && !h.is_invalid()
            && !h.0.is_null()
        {
            unsafe {
                let _ = CloseHandle(*h);
            }
            h.0 = std::ptr::null_mut();
        }
    }
}

impl SpawnedChildHandle {
    fn try_has_exited(&mut self) -> bool {
        match self {
            Self::Std(child) => matches!(child.try_wait(), Ok(Some(_))),
            Self::Win32(h) => {
                if h.is_invalid() || h.0.is_null() {
                    return true;
                }
                unsafe { WaitForSingleObject(*h, 0) == WAIT_OBJECT_0 }
            }
        }
    }
}

fn quote_supervisor_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_string();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        if ch == '\\' {
            backslashes += 1;
        } else if ch == '"' {
            out.push_str(&"\\".repeat(backslashes * 2 + 1));
            out.push('"');
            backslashes = 0;
        } else {
            out.push_str(&"\\".repeat(backslashes));
            backslashes = 0;
            out.push(ch);
        }
    }
    out.push_str(&"\\".repeat(backslashes * 2));
    out.push('"');
    out
}

fn spawn_demoted_medium_il_child(spec: &ChildLaunchSpec) -> Result<(u32, HANDLE), String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    let token = build_medium_il_demoted_token()
        .map_err(|e| format!("构建隔离域 {:?} Medium-IL 降权令牌失败: {e}", spec.domain))?;

    let mut cmd_parts = vec![quote_supervisor_arg(&spec.executable.display().to_string())];
    for a in &spec.args {
        cmd_parts.push(quote_supervisor_arg(a));
    }
    let mut cmd_w: Vec<u16> = OsStr::new(&cmd_parts.join(" "))
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let app_w: Vec<u16> = spec
        .executable
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let mut env_map: std::collections::BTreeMap<String, String> = std::env::vars().collect();
    env_map.insert(
        "TOOLS3000_DATA_ROOT".to_string(),
        spec.data_dir.display().to_string(),
    );
    env_map.insert(
        "TOOLS3000_RUNTIME_NS".to_string(),
        spec.namespace_prefix.clone(),
    );
    env_map.insert(
        "TOOLS3000_ALLOW_SCM_SERVICE".to_string(),
        if spec.allow_scm_service { "1" } else { "0" }.to_string(),
    );
    let mut env_block: Vec<u16> = Vec::new();
    for (k, v) in env_map {
        env_block.extend(OsStr::new(&format!("{k}={v}")).encode_wide());
        env_block.push(0);
    }
    env_block.push(0);

    let si = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut pi = PROCESS_INFORMATION::default();
    let ok = unsafe {
        CreateProcessAsUserW(
            token.raw_handle(),
            app_w.as_ptr(),
            cmd_w.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            CREATE_NO_WINDOW.0 | CREATE_UNICODE_ENVIRONMENT.0,
            env_block.as_ptr().cast(),
            std::ptr::null(),
            &si,
            &mut pi,
        )
    };
    if ok == 0 {
        let code = unsafe { GetLastError().0 };
        return Err(format!(
            "CreateProcessAsUserW(Medium-IL) 拉起隔离域 {:?} 失败 (win32Error={code})",
            spec.domain
        ));
    }
    if !pi.hThread.is_invalid() && !pi.hThread.0.is_null() {
        unsafe {
            let _ = CloseHandle(pi.hThread);
        }
    }
    Ok((pi.dwProcessId, pi.hProcess))
}

/// 生产级进程拉起器（记录已拉起子进程句柄，支持精准回收、Medium-IL 降权与命名空间环境变量透传）。
#[derive(Default)]
pub struct Win32ProcessSpawner {
    children: Mutex<HashMap<(SupervisedDomain, u32), SpawnedChildHandle>>,
}

impl Win32ProcessSpawner {
    pub fn new() -> Self {
        Self::default()
    }

    fn reap_finished_locked(children: &mut HashMap<(SupervisedDomain, u32), SpawnedChildHandle>) {
        // 惰性清理已退出子进程（`try_wait` / `WaitForSingleObject(h, 0)`），释放表项并由 Drop 闭环 `CloseHandle`
        children.retain(|_, entry| !entry.try_has_exited());
    }

    #[cfg(test)]
    fn tracked_child_count(&self) -> usize {
        self.children
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .len()
    }
}

impl ProcessSpawner for Win32ProcessSpawner {
    fn spawn(&self, spec: &ChildLaunchSpec) -> Result<u32, String> {
        if !spec.executable.is_file() {
            return Err(format!(
                "隔离域 {:?} 可执行文件不存在: {}",
                spec.domain,
                spec.executable.display()
            ));
        }
        if spec.medium_il && crate::elevation::is_current_process_elevated() {
            let (pid, proc_h) = spawn_demoted_medium_il_child(spec)?;
            let mut guard = self.children.lock().unwrap_or_else(|p| p.into_inner());
            Self::reap_finished_locked(&mut guard);
            guard.insert((spec.domain, pid), SpawnedChildHandle::Win32(proc_h));
            return Ok(pid);
        }
        let mut cmd = Command::new(&spec.executable);
        cmd.args(&spec.args);
        cmd.env("TOOLS3000_DATA_ROOT", &spec.data_dir);
        cmd.env("TOOLS3000_RUNTIME_NS", &spec.namespace_prefix);
        cmd.env(
            "TOOLS3000_ALLOW_SCM_SERVICE",
            if spec.allow_scm_service { "1" } else { "0" },
        );
        let child = cmd
            .spawn()
            .map_err(|e| format!("拉起隔离域 {:?} 失败: {e}", spec.domain))?;
        let pid = child.id();
        let mut guard = self.children.lock().unwrap_or_else(|p| p.into_inner());
        Self::reap_finished_locked(&mut guard);
        guard.insert((spec.domain, pid), SpawnedChildHandle::Std(child));
        Ok(pid)
    }

    fn terminate(&self, domain: SupervisedDomain, pid: u32) -> bool {
        let entry_opt = {
            let mut guard = self.children.lock().unwrap_or_else(|p| p.into_inner());
            Self::reap_finished_locked(&mut guard);
            guard.remove(&(domain, pid))
        };
        if let Some(mut entry) = entry_opt {
            match &mut entry {
                SpawnedChildHandle::Std(child) => {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                SpawnedChildHandle::Win32(h) => {
                    if !h.is_invalid() && !h.0.is_null() {
                        unsafe {
                            let _ = TerminateProcess(*h, 1);
                            let _ = WaitForSingleObject(*h, 2000);
                        }
                    }
                }
            }
            return true;
        }
        false
    }
}

/// 假死探活与自愈执行结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HungCheckOutcome {
    /// 非交互显隐命令，直接 0 开销跳过。
    SkippedNonRevealCommand,
    /// 尚未连接或处于 3000ms 启动宽限期内，跳过探活。
    WithinStartupGraceOrDormant,
    /// 窗口健康，无需恢复。
    Healthy,
    /// 实锤假死但处于 15000ms 冷却期内，跳过重启防风暴。
    HungCooldownSuppressed { pid: u32 },
    /// 实锤假死且通过冷却门禁，已终结旧进程并拉起新实例。
    Recovered { old_pid: u32, new_pid: u32 },
    /// 实锤假死但拉起恢复失败。
    RecoveryFailed { old_pid: u32, reason: String },
}

/// 单个托管隔离域的状态槽。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DomainSlotSnapshot {
    pub domain: SupervisedDomain,
    pub state: DomainRuntimeState,
    pub pid: Option<u32>,
    pub connected_since_tick_ms: u64,
    pub launch_count: u32,
    pub recovery_count: u32,
    pub last_worker_mode: Option<String>,
    pub medium_il: bool,
}

#[derive(Debug)]
struct DomainSlot {
    domain: SupervisedDomain,
    state: DomainRuntimeState,
    pid: Option<u32>,
    connected_since_tick_ms: u64,
    launch_count: u32,
    recovery_count: u32,
    last_worker_mode: Option<String>,
    hung_policy: HungHostRecoveryPolicy,
}

impl DomainSlot {
    fn dormant(domain: SupervisedDomain) -> Self {
        Self {
            domain,
            state: DomainRuntimeState::Dormant,
            pid: None,
            connected_since_tick_ms: 0,
            launch_count: 0,
            recovery_count: 0,
            last_worker_mode: None,
            hung_policy: HungHostRecoveryPolicy::default(),
        }
    }

    fn snapshot(&self) -> DomainSlotSnapshot {
        DomainSlotSnapshot {
            domain: self.domain,
            state: self.state,
            pid: self.pid,
            connected_since_tick_ms: self.connected_since_tick_ms,
            launch_count: self.launch_count,
            recovery_count: self.recovery_count,
            last_worker_mode: self.last_worker_mode.clone(),
            medium_il: self.domain.requires_medium_il(),
        }
    }
}

struct SupervisorInner {
    slots: HashMap<SupervisedDomain, DomainSlot>,
    bridges: HashMap<SupervisedDomain, Arc<MessageBridge>>,
    window_kit: WindowKitController,
}

/// 方案 A+ 5 隔离域统一监督器（冷启全量 `Dormant`，绝不误拉搜索服务与 MediaWorker）。
pub struct HostSupervisor {
    namespace: RuntimeNamespace,
    bin_dir: PathBuf,
    data_dir: PathBuf,
    spawner: Arc<dyn ProcessSpawner>,
    hung_prober: Arc<dyn HungWindowProber>,
    shutdown_coordinator: Arc<ProcessShutdownCoordinator>,
    shutting_down: AtomicBool,
    pipe_seq: AtomicU64,
    pipe_sessions: Mutex<HashMap<SupervisedDomain, DuplexPipeHostSession>>,
    managed_registry: Arc<ManagedChildRegistry>,
    inner: Mutex<SupervisorInner>,
}

impl HostSupervisor {
    pub fn new(
        namespace: RuntimeNamespace,
        bin_dir: PathBuf,
        shutdown_coordinator: Arc<ProcessShutdownCoordinator>,
    ) -> Self {
        let roaming = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let data_dir = namespace.resolve_data_dir(&bin_dir, &roaming);
        Self::with_data_dir(namespace, bin_dir, data_dir, shutdown_coordinator)
    }

    pub fn with_data_dir(
        namespace: RuntimeNamespace,
        bin_dir: PathBuf,
        data_dir: PathBuf,
        shutdown_coordinator: Arc<ProcessShutdownCoordinator>,
    ) -> Self {
        Self::with_backends_and_data_dir(
            namespace,
            bin_dir,
            data_dir,
            Arc::new(Win32ProcessSpawner::new()),
            Arc::new(Win32HungWindowProber),
            shutdown_coordinator,
        )
    }

    /// 依赖注入构造器（便于 100% 离线确定性集成测试）。
    pub fn with_backends(
        namespace: RuntimeNamespace,
        bin_dir: PathBuf,
        spawner: Arc<dyn ProcessSpawner>,
        hung_prober: Arc<dyn HungWindowProber>,
        shutdown_coordinator: Arc<ProcessShutdownCoordinator>,
    ) -> Self {
        let data_dir = namespace.resolve_data_dir(&bin_dir, &std::env::temp_dir());
        Self::with_backends_and_data_dir(
            namespace,
            bin_dir,
            data_dir,
            spawner,
            hung_prober,
            shutdown_coordinator,
        )
    }

    pub fn with_backends_and_data_dir(
        namespace: RuntimeNamespace,
        bin_dir: PathBuf,
        data_dir: PathBuf,
        spawner: Arc<dyn ProcessSpawner>,
        hung_prober: Arc<dyn HungWindowProber>,
        shutdown_coordinator: Arc<ProcessShutdownCoordinator>,
    ) -> Self {
        let mut slots = HashMap::new();
        for domain in SupervisedDomain::ALL {
            slots.insert(domain, DomainSlot::dormant(domain));
        }
        let managed_registry = Arc::new(ManagedChildRegistry::new(
            namespace.clone(),
            bin_dir.clone(),
            data_dir.clone(),
        ));
        Self {
            namespace,
            bin_dir,
            data_dir,
            spawner,
            hung_prober,
            shutdown_coordinator,
            shutting_down: AtomicBool::new(false),
            pipe_seq: AtomicU64::new(1),
            pipe_sessions: Mutex::new(HashMap::new()),
            managed_registry,
            inner: Mutex::new(SupervisorInner {
                slots,
                bridges: HashMap::new(),
                window_kit: WindowKitController::new(),
            }),
        }
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn managed_registry(&self) -> Arc<ManagedChildRegistry> {
        Arc::clone(&self.managed_registry)
    }

    /// 构造某隔离域的标准启动规格（严格绑定同机隔离命名空间与双管/父进程上下文）。
    pub fn build_launch_spec(
        &self,
        domain: SupervisedDomain,
        worker_mode: Option<&str>,
    ) -> ChildLaunchSpec {
        self.build_launch_spec_with_pipe(domain, worker_mode, None)
    }

    /// 构造带 OVERLAPPED 双单向命名管道前缀的隔离域启动规格（100% 对齐 `--role <main|clipboard> --pipe <prefix> --parent-pid <selfPid> --app-dir <binDir>`）。
    pub fn build_launch_spec_with_pipe(
        &self,
        domain: SupervisedDomain,
        worker_mode: Option<&str>,
        pipe_prefix: Option<&str>,
    ) -> ChildLaunchSpec {
        let executable = self.bin_dir.join(domain.executable_name());
        let self_pid = std::process::id();
        let mut args = match domain {
            SupervisedDomain::Domain2MainGpui => {
                let mut v = vec!["--role".to_string(), "main".to_string()];
                if let Some(prefix) = pipe_prefix {
                    v.push("--pipe".to_string());
                    v.push(prefix.to_string());
                }
                v.push("--parent-pid".to_string());
                v.push(self_pid.to_string());
                v.push("--app-dir".to_string());
                v.push(self.bin_dir.display().to_string());
                v
            }
            SupervisedDomain::Domain3ClipboardGpui => {
                let mut v = vec!["--role".to_string(), "clipboard".to_string()];
                if let Some(prefix) = pipe_prefix {
                    v.push("--pipe".to_string());
                    v.push(prefix.to_string());
                }
                v.push("--parent-pid".to_string());
                v.push(self_pid.to_string());
                v.push("--app-dir".to_string());
                v.push(self.bin_dir.display().to_string());
                v
            }
            SupervisedDomain::Domain3WindowKit => {
                let mut v = vec!["--managed".to_string()];
                if let Some(prefix) = pipe_prefix {
                    v.push("--pipe".to_string());
                    v.push(prefix.to_string());
                }
                v.push("--parent-pid".to_string());
                v.push(self_pid.to_string());
                v.push("--app-dir".to_string());
                v.push(self.bin_dir.display().to_string());
                v
            }
            SupervisedDomain::Domain4MediaWorker => {
                let mode = worker_mode.unwrap_or("ocr").trim();
                let safe_mode = if mode.is_empty() { "ocr" } else { mode };
                vec![
                    format!("--worker={safe_mode}"),
                    "--parent-pid".to_string(),
                    self_pid.to_string(),
                ]
            }
            SupervisedDomain::Domain5SearchService => vec!["--demand-start".to_string()],
        };
        args.push("--namespace".to_string());
        args.push(self.namespace.prefix.clone());

        ChildLaunchSpec {
            domain,
            executable,
            args,
            namespace_prefix: self.namespace.prefix.clone(),
            data_dir: self.data_dir.clone(),
            allow_scm_service: self.namespace.allow_scm_service,
            pipe_prefix: pipe_prefix.map(str::to_string),
            parent_pid: self_pid,
            app_dir: self.bin_dir.clone(),
            medium_il: domain.requires_medium_il(),
        }
    }

    /// 按需确保 Domain 2 主 GPUI 或 Domain 3 独立剪贴板 GPUI 已拉起（无管道轻量版，保留单测兼容）。
    pub fn ensure_gpui_domain(
        &self,
        domain: SupervisedDomain,
        now_ms: u64,
    ) -> Result<u32, String> {
        self.ensure_gpui_domain_internal(domain, None, true, now_ms)
    }

    /// 按需确保 Domain 2/3 GPUI 宿主已拉起并绑定 OVERLAPPED 双单向 `_c2h`/`_h2c` 管道 (`DuplexPipeHostSession`)。
    pub fn ensure_gpui_domain_with_bridge(
        &self,
        domain: SupervisedDomain,
        bridge: Arc<MessageBridge>,
        preserve_focus: bool,
        now_ms: u64,
    ) -> Result<u32, String> {
        self.ensure_gpui_domain_internal(domain, Some(bridge), preserve_focus, now_ms)
    }

    /// 按需确保 P3 `Tools3000_Overlay.exe` 已拉起并绑定双工 `_c2h`/`_h2c` 管道 (`DuplexPipeHostSession`)。
    pub fn ensure_overlay_domain_with_bridge(
        &self,
        bridge: Arc<MessageBridge>,
        preserve_focus: bool,
        now_ms: u64,
    ) -> Result<u32, String> {
        self.ensure_gpui_domain_internal(
            SupervisedDomain::Domain3WindowKit,
            Some(bridge),
            preserve_focus,
            now_ms,
        )
    }

    fn create_duplex_pipe_session_for_domain(
        &self,
        domain: SupervisedDomain,
        msg_bridge: Arc<MessageBridge>,
    ) -> Result<(String, DuplexPipeHostSession), String> {
        let seq = self.pipe_seq.fetch_add(1, Ordering::Relaxed);
        let self_pid = std::process::id();
        let (sid, user_sid) = match probe_current_session_identity() {
            Ok(id) => (id.session_id, id.user_sid),
            Err(_) => (0, String::new()),
        };
        let tag = match domain {
            SupervisedDomain::Domain2MainGpui => "gpui",
            SupervisedDomain::Domain3ClipboardGpui => "clipboard",
            SupervisedDomain::Domain3WindowKit => "overlay",
            _ => "ui",
        };
        let prefix = format!(
            "{}_{}_{}",
            self.namespace.scoped_pipe_name(tag, sid, &user_sid),
            self_pid,
            seq
        );
        let sddl = build_current_user_pipe_sddl(&user_sid, true);
        let names = DuplexPipeNames {
            prefix: prefix.clone(),
            c2h_pipe: format!("{prefix}_c2h"),
            h2c_pipe: format!("{prefix}_h2c"),
            sddl,
        };
        let sess = DuplexPipeHostSession::start(names, msg_bridge, FrameLimit::Ui32MiB, None)?;
        Ok((prefix, sess))
    }

    fn ensure_gpui_domain_internal(
        &self,
        domain: SupervisedDomain,
        bridge: Option<Arc<MessageBridge>>,
        preserve_focus: bool,
        now_ms: u64,
    ) -> Result<u32, String> {
        if !matches!(
            domain,
            SupervisedDomain::Domain2MainGpui
                | SupervisedDomain::Domain3ClipboardGpui
                | SupervisedDomain::Domain3WindowKit
        ) {
            return Err(format!("非法 UI/合成器域标识: {domain:?}"));
        }
        let effective_bridge = {
            let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(ref msg_bridge) = bridge {
                guard.bridges.insert(domain, Arc::clone(msg_bridge));
            }
            let eff_bridge = bridge.or_else(|| guard.bridges.get(&domain).cloned());
            let slot = guard
                .slots
                .get(&domain)
                .ok_or_else(|| "GPUI 域槽缺失".to_string())?;
            if slot.state == DomainRuntimeState::Running
                && let Some(pid) = slot.pid
            {
                drop(guard);
                if !preserve_focus && pid != 0 {
                    let _ = unsafe { AllowSetForegroundWindow(pid) };
                }
                return Ok(pid);
            }
            eff_bridge
        };

        let mut pipe_prefix_opt = None;
        let mut started_session = None;
        if let Some(msg_bridge) = effective_bridge {
            let (prefix, sess) = self.create_duplex_pipe_session_for_domain(domain, msg_bridge)?;
            pipe_prefix_opt = Some(prefix);
            started_session = Some(sess);
        }

        let spec = self.build_launch_spec_with_pipe(domain, None, pipe_prefix_opt.as_deref());
        let pid = match self.spawner.spawn(&spec) {
            Ok(pid) => pid,
            Err(err) => {
                if let Some(sess) = started_session {
                    sess.stop();
                }
                return Err(err);
            }
        };

        let conflict_pid = {
            let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let Some(slot) = guard.slots.get_mut(&domain) else {
                drop(guard);
                if let Some(sess) = started_session {
                    sess.stop();
                }
                let _ = self.spawner.terminate(domain, pid);
                return Err("GPUI 域槽缺失".to_string());
            };
            if slot.state == DomainRuntimeState::Running
                && let Some(existing_pid) = slot.pid
            {
                Some(existing_pid)
            } else {
                slot.state = DomainRuntimeState::Running;
                slot.pid = Some(pid);
                slot.connected_since_tick_ms = now_ms.max(1);
                slot.launch_count = slot.launch_count.saturating_add(1);
                None
            }
        };
        if let Some(existing_pid) = conflict_pid {
            if let Some(sess) = started_session {
                let _ = sess.send_envelope(&HostEnvelope::shutdown(), OutboundPriority::ControlHigh);
                sess.stop();
            }
            let _ = self.spawner.terminate(domain, pid);
            if !preserve_focus && existing_pid != 0 {
                let _ = unsafe { AllowSetForegroundWindow(existing_pid) };
            }
            return Ok(existing_pid);
        }
        if let Some(sess) = started_session {
            self.pipe_sessions
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(domain, sess);
        }
        if !preserve_focus && pid != 0 {
            let _ = unsafe { AllowSetForegroundWindow(pid) };
        }
        t3k_info!("按需拉起隔离域 {:?} 成功，PID={}", domain, pid);
        Ok(pid)
    }

    /// 向已建连隔离域的 `DuplexPipeHostSession` 非阻塞入队发送信封。
    pub fn send_gpui_envelope(
        &self,
        domain: SupervisedDomain,
        env: &HostEnvelope,
        priority: OutboundPriority,
    ) -> bool {
        let guard = self.pipe_sessions.lock().unwrap_or_else(|p| p.into_inner());
        let Some(sess) = guard.get(&domain) else {
            return false;
        };
        sess.send_envelope(env, priority).is_ok()
    }

    /// 查询当前活跃隔离域的命名管道前缀（供诊断与测试校验）。
    pub fn active_pipe_prefix(&self, domain: SupervisedDomain) -> Option<String> {
        self.pipe_sessions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&domain)
            .map(|s| s.names().prefix.clone())
    }

    /// 交互显隐命令前置假死探活自愈 + 显式前台移交裁决（5 阶段短锁拆分：绝不持锁跨 `hung_prober` 与 `terminate`/`spawn`）。
    ///
    /// 返回 `(HungCheckOutcome, foreground_granted)`。
    pub fn guard_gpui_command_and_handoff(
        &self,
        domain: SupervisedDomain,
        method: &str,
        payload: &Value,
        now_ms: u64,
    ) -> (HungCheckOutcome, bool) {
        if !is_interactive_window_reveal_command(method) {
            let active_pid = {
                let guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
                let Some(slot) = guard.slots.get(&domain) else {
                    return (HungCheckOutcome::WithinStartupGraceOrDormant, false);
                };
                slot.pid.unwrap_or(0)
            };
            let fg_granted = grant_foreground_if_allowed(active_pid, method, payload);
            return (HungCheckOutcome::SkippedNonRevealCommand, fg_granted);
        }

        // Phase 1（短锁 1）：只读状态与探活资格检查，绝不提前修改 slot 或 hung_policy
        let pid_to_probe = {
            let guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let Some(slot) = guard.slots.get(&domain) else {
                return (HungCheckOutcome::WithinStartupGraceOrDormant, false);
            };
            let connected = slot.state == DomainRuntimeState::Running && slot.pid.is_some();
            if !slot
                .hung_policy
                .can_probe_now(connected, slot.connected_since_tick_ms, now_ms)
            {
                let active_pid = slot.pid.unwrap_or(0);
                drop(guard);
                let fg_granted = grant_foreground_if_allowed(active_pid, method, payload);
                return (HungCheckOutcome::WithinStartupGraceOrDormant, fg_granted);
            }
            slot.pid.unwrap_or(0)
        };

        // Phase 2（无锁）：执行 150ms 假死探活；健康直接短路返回（绝不修改冷却状态）
        if !self
            .hung_prober
            .is_process_top_window_hung(pid_to_probe, HUNG_HOST_PROBE_TIMEOUT_MS)
        {
            let active_pid = {
                let guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
                guard
                    .slots
                    .get(&domain)
                    .and_then(|s| s.pid)
                    .unwrap_or(0)
            };
            let fg_granted = grant_foreground_if_allowed(active_pid, method, payload);
            return (HungCheckOutcome::Healthy, fg_granted);
        }

        // Phase 3（短锁 2，仅当实锤假死）：复核 PID/冷却并摘除旧槽位与旧管道
        let cached_bridge = {
            let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let bridge = guard.bridges.get(&domain).cloned();
            let Some(slot) = guard.slots.get_mut(&domain) else {
                return (HungCheckOutcome::WithinStartupGraceOrDormant, false);
            };
            if slot.state != DomainRuntimeState::Running || slot.pid != Some(pid_to_probe) {
                let active_pid = slot.pid.unwrap_or(0);
                drop(guard);
                let fg_granted = grant_foreground_if_allowed(active_pid, method, payload);
                return (HungCheckOutcome::WithinStartupGraceOrDormant, fg_granted);
            }
            if !slot.hung_policy.should_attempt_recovery(now_ms) {
                drop(guard);
                let fg_granted = grant_foreground_if_allowed(pid_to_probe, method, payload);
                return (
                    HungCheckOutcome::HungCooldownSuppressed { pid: pid_to_probe },
                    fg_granted,
                );
            }
            slot.hung_policy.record_recovery_attempt(now_ms);
            slot.pid = None;
            slot.state = DomainRuntimeState::Dormant;
            slot.connected_since_tick_ms = 0;
            bridge
        };

        let old_pipe = self
            .pipe_sessions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&domain);

        // Phase 4（无锁）：关闭旧双工管道、终结旧假死进程、按缓存 bridge 重建双工管道并拉起新实例
        if let Some(old_sess) = old_pipe {
            let _ = old_sess.send_envelope(&HostEnvelope::shutdown(), OutboundPriority::ControlHigh);
            old_sess.stop();
        }
        let _ = self.spawner.terminate(domain, pid_to_probe);

        let (pipe_prefix_opt, mut started_session) = if let Some(msg_bridge) = cached_bridge {
            match self.create_duplex_pipe_session_for_domain(domain, msg_bridge) {
                Ok((prefix, sess)) => (Some(prefix), Some(sess)),
                Err(reason) => {
                    return (
                        HungCheckOutcome::RecoveryFailed {
                            old_pid: pid_to_probe,
                            reason,
                        },
                        false,
                    );
                }
            }
        } else {
            (None, None)
        };

        let spec = self.build_launch_spec_with_pipe(domain, None, pipe_prefix_opt.as_deref());
        let new_pid = match self.spawner.spawn(&spec) {
            Ok(pid) => pid,
            Err(reason) => {
                if let Some(sess) = started_session.take() {
                    sess.stop();
                }
                return (
                    HungCheckOutcome::RecoveryFailed {
                        old_pid: pid_to_probe,
                        reason,
                    },
                    false,
                );
            }
        };

        // Phase 5（短锁 3）：冲突与关停校验后落库新 PID 与新管道；若冲突则锁外清理刚拉起的进程
        enum Phase5Action {
            Store,
            Conflict { existing_pid: u32 },
            ShuttingDown,
        }

        let action = {
            let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if self.shutting_down.load(Ordering::Acquire)
                || self.shutdown_coordinator.is_os_shutdown_in_progress()
            {
                Phase5Action::ShuttingDown
            } else if let Some(slot) = guard.slots.get_mut(&domain) {
                if let Some(existing_pid) = slot.pid {
                    Phase5Action::Conflict { existing_pid }
                } else {
                    slot.pid = Some(new_pid);
                    slot.state = DomainRuntimeState::Running;
                    slot.connected_since_tick_ms = now_ms.max(1);
                    slot.launch_count = slot.launch_count.saturating_add(1);
                    slot.recovery_count = slot.recovery_count.saturating_add(1);
                    Phase5Action::Store
                }
            } else {
                Phase5Action::ShuttingDown
            }
        };

        match action {
            Phase5Action::Store => {
                if let Some(sess) = started_session.take() {
                    let prev_sess = self
                        .pipe_sessions
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .insert(domain, sess);
                    if let Some(stale) = prev_sess {
                        let _ = stale
                            .send_envelope(&HostEnvelope::shutdown(), OutboundPriority::ControlHigh);
                        stale.stop();
                    }
                }
                t3k_warn!(
                    "检测到 {:?} (PID={}) 实锤假死，已自动回收并拉起新实例 PID={}",
                    domain,
                    pid_to_probe,
                    new_pid
                );
                let fg_granted = grant_foreground_if_allowed(new_pid, method, payload);
                (
                    HungCheckOutcome::Recovered {
                        old_pid: pid_to_probe,
                        new_pid,
                    },
                    fg_granted,
                )
            }
            Phase5Action::Conflict { existing_pid } => {
                if let Some(sess) = started_session.take() {
                    let _ =
                        sess.send_envelope(&HostEnvelope::shutdown(), OutboundPriority::ControlHigh);
                    sess.stop();
                }
                let _ = self.spawner.terminate(domain, new_pid);
                let fg_granted = grant_foreground_if_allowed(existing_pid, method, payload);
                (
                    HungCheckOutcome::Recovered {
                        old_pid: pid_to_probe,
                        new_pid: existing_pid,
                    },
                    fg_granted,
                )
            }
            Phase5Action::ShuttingDown => {
                if let Some(sess) = started_session.take() {
                    let _ =
                        sess.send_envelope(&HostEnvelope::shutdown(), OutboundPriority::ControlHigh);
                    sess.stop();
                }
                let _ = self.spawner.terminate(domain, new_pid);
                (
                    HungCheckOutcome::RecoveryFailed {
                        old_pid: pid_to_probe,
                        reason: "supervisor is shutting down".to_string(),
                    },
                    false,
                )
            }
        }
    }

    /// 同步配置到 Domain 3 WindowKit 控制器：出厂全关 0 进程，仅启用至少一个子开关时才拉起。
    pub fn sync_window_kit_from_config(
        &self,
        store: &ConfigStore,
        now_ms: u64,
    ) -> Result<WindowKitDesiredAction, String> {
        let (action, stop_pid) = {
            let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let action = guard.window_kit.sync_from_config(store);
            let stop_pid = self.prepare_window_kit_action_locked(&mut guard, action);
            (action, stop_pid)
        };
        self.finish_window_kit_action_unlocked(action, stop_pid, now_ms)?;
        Ok(action)
    }

    /// 显式按开关结构体同步 Domain 3 WindowKit 状态（便捷供测试与热切换调用）。
    pub fn sync_window_kit_policy(
        &self,
        master_enabled: bool,
        features: WindowKitFeatures,
        now_ms: u64,
    ) -> Result<WindowKitDesiredAction, String> {
        let (action, stop_pid) = {
            let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let action = guard
                .window_kit
                .update_policy(master_enabled, features, false);
            let stop_pid = self.prepare_window_kit_action_locked(&mut guard, action);
            (action, stop_pid)
        };
        self.finish_window_kit_action_unlocked(action, stop_pid, now_ms)?;
        Ok(action)
    }

    fn prepare_window_kit_action_locked(
        &self,
        guard: &mut SupervisorInner,
        action: WindowKitDesiredAction,
    ) -> Option<u32> {
        let domain = SupervisedDomain::Domain3WindowKit;
        match action {
            WindowKitDesiredAction::StopManaged => {
                let stop_pid = guard.slots.get_mut(&domain).and_then(|slot| {
                    let pid = slot.pid.take();
                    slot.state = DomainRuntimeState::Dormant;
                    slot.connected_since_tick_ms = 0;
                    pid
                });
                guard.window_kit.set_process_alive(false);
                stop_pid
            }
            WindowKitDesiredAction::DegradedCircuitBreakerOpen => {
                if let Some(slot) = guard.slots.get_mut(&domain) {
                    slot.pid = None;
                    slot.state = DomainRuntimeState::CircuitBreakerOpen;
                }
                guard.window_kit.set_process_alive(false);
                None
            }
            WindowKitDesiredAction::LaunchManaged
            | WindowKitDesiredAction::StayStopped
            | WindowKitDesiredAction::ReloadConfig => None,
        }
    }

    fn finish_window_kit_action_unlocked(
        &self,
        action: WindowKitDesiredAction,
        stop_pid: Option<u32>,
        now_ms: u64,
    ) -> Result<(), String> {
        let domain = SupervisedDomain::Domain3WindowKit;
        match action {
            WindowKitDesiredAction::LaunchManaged => {
                let spec = self.build_launch_spec(domain, None);
                let pid = self.spawner.spawn(&spec)?;
                let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
                guard.window_kit.set_process_alive(true);
                if let Some(slot) = guard.slots.get_mut(&domain) {
                    slot.state = DomainRuntimeState::Running;
                    slot.pid = Some(pid);
                    slot.connected_since_tick_ms = now_ms.max(1);
                    slot.launch_count = slot.launch_count.saturating_add(1);
                }
            }
            WindowKitDesiredAction::StopManaged => {
                let pipe_opt = self
                    .pipe_sessions
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .remove(&domain);
                if let Some(sess) = pipe_opt {
                    let _ =
                        sess.send_envelope(&HostEnvelope::shutdown(), OutboundPriority::ControlHigh);
                    sess.stop();
                }
                if let Some(pid) = stop_pid {
                    let _ = self.spawner.terminate(domain, pid);
                }
            }
            WindowKitDesiredAction::DegradedCircuitBreakerOpen
            | WindowKitDesiredAction::StayStopped
            | WindowKitDesiredAction::ReloadConfig => {}
        }
        Ok(())
    }

    /// 汇报 Domain 3 WindowKit 意外退出：接入 30s 滚动窗 `> 2` 次崩溃熔断器（OS 关机态自动跳过重启）。
    pub fn on_window_kit_unexpected_exit(&self, now_ms: u64) -> Option<CrashRecoveryDecision> {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let domain = SupervisedDomain::Domain3WindowKit;
        if let Some(slot) = guard.slots.get_mut(&domain) {
            slot.pid = None;
            slot.state = DomainRuntimeState::Dormant;
        }
        let decision = guard
            .window_kit
            .on_unexpected_exit_with_coordinator(now_ms, &self.shutdown_coordinator);
        if matches!(
            decision,
            Some(CrashRecoveryDecision::CircuitBreakerTripped { .. })
        ) && let Some(slot) = guard.slots.get_mut(&domain)
        {
            slot.state = DomainRuntimeState::CircuitBreakerOpen;
        }
        decision
    }

    /// 同步 WindowKit 全屏/远控正交静音位。
    pub fn sync_window_kit_muted_flags(&self, fullscreen_muted: bool, remote_muted: bool) -> u32 {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .window_kit
            .sync_muted_flags(fullscreen_muted, remote_muted)
    }

    /// 按需拉起 Domain 4 媒体/AI 短命 Worker（`--worker=<mode>`），硬崩 0 连坐域 1 主内核。
    pub fn launch_media_worker(&self, mode: &str, now_ms: u64) -> Result<u32, String> {
        let trimmed = mode.trim();
        if trimmed.is_empty()
            || !trimmed
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(format!("非法 MediaWorker 模式参数: '{mode}'"));
        }
        let domain = SupervisedDomain::Domain4MediaWorker;
        let spec = self.build_launch_spec(domain, Some(trimmed));
        let pid = self.spawner.spawn(&spec)?;
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(slot) = guard.slots.get_mut(&domain) {
            slot.state = DomainRuntimeState::Running;
            slot.pid = Some(pid);
            slot.connected_since_tick_ms = now_ms.max(1);
            slot.launch_count = slot.launch_count.saturating_add(1);
            slot.last_worker_mode = Some(trimmed.to_string());
        }
        Ok(pid)
    }

    /// 回收短命 MediaWorker（幂等，用于 OCR/录屏任务结束后的即时内存归零；锁外执行 terminate）。
    pub fn stop_media_worker(&self) -> bool {
        let domain = SupervisedDomain::Domain4MediaWorker;
        let pid_opt = {
            let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let Some(slot) = guard.slots.get_mut(&domain) else {
                return false;
            };
            let pid = slot.pid.take();
            if pid.is_some() {
                slot.state = DomainRuntimeState::Dormant;
                slot.connected_since_tick_ms = 0;
            }
            pid
        };
        if let Some(pid) = pid_opt {
            self.spawner.terminate(domain, pid)
        } else {
            false
        }
    }

    /// Domain 5 搜索服务 `DEMAND_START` 生命周期硬门控：
    /// 主程序启动 / 隐藏预载 / 设置轮询 / 窗口获焦 / 主程序退出 **绝对禁止拉起搜索服务**！
    pub fn request_search_service(
        &self,
        trigger: SearchLifecycleTrigger,
        raw_query: &str,
        feature_enabled: bool,
        now_ms: u64,
    ) -> Result<DemandStartDecision, String> {
        let viewport_filter = ViewportFilterOptions::default();
        let decision = evaluate_demand_start_guard(
            trigger,
            raw_query,
            false,
            &viewport_filter,
            feature_enabled,
        );
        if !decision.allow_start_service {
            return Ok(decision);
        }
        // 非正式命名空间未授权 SCM 服务时，严禁碰触本机共享 Tools3000_Service
        if !self.namespace.allow_scm_service {
            return Ok(DemandStartDecision {
                allow_start_service: false,
                bypass_to_local_only: true,
                reason: "sandbox_namespace_scm_disabled",
            });
        }

        let domain = SupervisedDomain::Domain5SearchService;
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(slot) = guard.slots.get_mut(&domain)
            && slot.state != DomainRuntimeState::Running
        {
            let spec = self.build_launch_spec(domain, None);
            let pid = self.spawner.spawn(&spec)?;
            slot.state = DomainRuntimeState::Running;
            slot.pid = Some(pid);
            slot.connected_since_tick_ms = now_ms.max(1);
            slot.launch_count = slot.launch_count.saturating_add(1);
        }
        Ok(decision)
    }

    /// 优雅停止全部主控子域（遵循搜索服务生命周期契约：主程序退出时绝不强制终止已按需拉起的搜索服务）。
    pub fn shutdown_managed_domains(&self) {
        self.shutting_down.store(true, Ordering::Release);
        let drained_pipes: Vec<DuplexPipeHostSession> = self
            .pipe_sessions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .drain()
            .map(|(_, s)| s)
            .collect();
        let shutdown_env = HostEnvelope::shutdown();
        for sess in drained_pipes {
            let _ = sess.send_envelope(&shutdown_env, OutboundPriority::ControlHigh);
            sess.stop();
        }

        let to_terminate = {
            let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let mut victims = Vec::new();
            for domain in [
                SupervisedDomain::Domain2MainGpui,
                SupervisedDomain::Domain3ClipboardGpui,
                SupervisedDomain::Domain3WindowKit,
                SupervisedDomain::Domain4MediaWorker,
            ] {
                if let Some(slot) = guard.slots.get_mut(&domain) {
                    if let Some(pid) = slot.pid.take() {
                        victims.push((domain, pid));
                    }
                    slot.state = DomainRuntimeState::Dormant;
                    slot.connected_since_tick_ms = 0;
                    slot.hung_policy.reset();
                }
            }
            guard.bridges.clear();
            guard.window_kit.set_process_alive(false);
            victims
        };
        for (domain, pid) in to_terminate {
            let _ = self.spawner.terminate(domain, pid);
        }
        self.managed_registry.shutdown_all();
    }

    /// 获取全部 5 个隔离域的只读运行快照（保序输出，合并同一 `ManagedChildRegistry` 中的常驻实时状态）。
    pub fn snapshot_all_domains(&self) -> Vec<DomainSlotSnapshot> {
        let guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        SupervisedDomain::ALL
            .iter()
            .filter_map(|d| {
                let mut snap = guard.slots.get(d).map(DomainSlot::snapshot)?;
                if snap.pid.is_none() {
                    let role = match d {
                        SupervisedDomain::Domain2MainGpui => Some(ResidentRole::GpuiHost),
                        SupervisedDomain::Domain3WindowKit => Some(ResidentRole::OverlayHost),
                        SupervisedDomain::Domain5SearchService => Some(ResidentRole::SearchService),
                        _ => None,
                    };
                    if let Some(r) = role
                        && let Some(rpid) = self.managed_registry.resident_pid(r)
                    {
                        snap.pid = Some(rpid);
                        snap.state = DomainRuntimeState::Running;
                    }
                }
                Some(snap)
            })
            .collect()
    }

    /// 查询当前处于 `Running` 状态的受管隔离域总数（冷启动必须严格为 0）。
    pub fn active_domain_count(&self) -> usize {
        self.snapshot_all_domains()
            .into_iter()
            .filter(|s| s.state == DomainRuntimeState::Running)
            .count()
    }

    /// 序列化 5 隔离域运行状态为 JSON（供 `app.getSupervisorStatus` 与 `--probe-startup` 使用）。
    pub fn status_json(&self) -> Value {
        let domains = self.snapshot_all_domains();
        let active_count = domains
            .iter()
            .filter(|s| s.state == DomainRuntimeState::Running)
            .count();
        json!({
            "namespace": self.namespace.prefix,
            "allowScmService": self.namespace.allow_scm_service,
            "activeDomainCount": active_count,
            "totalManagedDomains": domains.len(),
            "domains": domains,
        })
    }
}

/// 便捷工具：返回当前二进制所在目录（用于定位同目录子域可执行文件）。
pub fn resolve_host_bin_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    use super::*;

    struct MockSpawner {
        next_pid: AtomicU32,
        spawned: Mutex<Vec<ChildLaunchSpec>>,
        terminated: Mutex<Vec<(SupervisedDomain, u32)>>,
    }

    impl MockSpawner {
        fn new() -> Self {
            Self {
                next_pid: AtomicU32::new(4000),
                spawned: Mutex::new(Vec::new()),
                terminated: Mutex::new(Vec::new()),
            }
        }
    }

    impl ProcessSpawner for MockSpawner {
        fn spawn(&self, spec: &ChildLaunchSpec) -> Result<u32, String> {
            self.spawned.lock().unwrap().push(spec.clone());
            Ok(self.next_pid.fetch_add(1, Ordering::SeqCst))
        }

        fn terminate(&self, domain: SupervisedDomain, pid: u32) -> bool {
            self.terminated.lock().unwrap().push((domain, pid));
            true
        }
    }

    struct MockProber {
        hung: AtomicBool,
    }

    impl HungWindowProber for MockProber {
        fn is_process_top_window_hung(&self, _pid: u32, _timeout: u32) -> bool {
            self.hung.load(Ordering::Acquire)
        }
    }

    #[test]
    fn hung_host_recovery_policy_enforces_3000ms_grace_and_15000ms_cooldown() {
        let mut policy = HungHostRecoveryPolicy::default();
        assert_eq!(policy.startup_grace_ms(), 3000);
        assert_eq!(policy.recovery_cooldown_ms(), 15000);

        // 未连接或 3000ms 宽限期内绝不探活
        assert!(!policy.can_probe_now(false, 1000, 10_000));
        assert!(!policy.can_probe_now(true, 0, 10_000));
        assert!(!policy.can_probe_now(true, 1000, 3999));
        assert!(policy.can_probe_now(true, 1000, 4000));

        // 首次允许自愈，自愈后 15000ms 内严格节流防风暴
        assert!(policy.should_attempt_recovery(5000));
        policy.record_recovery_attempt(5000);
        assert!(policy.has_recovered_once());
        assert!(!policy.should_attempt_recovery(19_999));
        assert!(policy.should_attempt_recovery(20_000));

        // 显式 reset 仅用于彻底停机复位
        policy.reset();
        assert!(!policy.has_recovered_once());
        assert!(policy.should_attempt_recovery(5001));
    }

    #[test]
    fn foreground_grant_policy_blocks_preserve_focus_clipboard_popup() {
        assert!(is_interactive_window_reveal_command("show"));
        assert!(is_interactive_window_reveal_command("toggle"));
        assert!(is_interactive_window_reveal_command("focusSearch"));
        assert!(!is_interactive_window_reveal_command("syncTheme"));

        assert!(should_grant_foreground_for_host_command_payload(
            "show",
            &json!({ "page": "general" })
        ));
        // 剪贴板无焦点弹窗 preserveFocus=true 绝对禁止授权抢焦
        assert!(!should_grant_foreground_for_host_command_payload(
            "show",
            &json!({ "preserveFocus": true })
        ));
        assert!(should_grant_foreground_for_host_event("settings.open"));
        assert!(!should_grant_foreground_for_host_event("theme.changed"));
    }

    #[test]
    fn five_domains_start_dormant_and_enforce_demand_start_and_hung_recovery() {
        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = "Tools3000RustSupTest".to_string();
        ns.allow_scm_service = true;

        let spawner = Arc::new(MockSpawner::new());
        let prober = Arc::new(MockProber {
            hung: AtomicBool::new(false),
        });
        let shutdown = Arc::new(ProcessShutdownCoordinator::new());

        let sup = HostSupervisor::with_backends(
            ns,
            PathBuf::from(r"C:\test\bin"),
            Arc::clone(&spawner) as Arc<dyn ProcessSpawner>,
            Arc::clone(&prober) as Arc<dyn HungWindowProber>,
            shutdown,
        );

        // 冷启动全量 5 域严格为 0 进程
        assert_eq!(sup.active_domain_count(), 0);

        // DEMAND_START 红线：冷启动/预载/轮询/获焦/退出一律禁止拉起搜索服务
        for forbidden in [
            SearchLifecycleTrigger::AppStartup,
            SearchLifecycleTrigger::HiddenGpuiPreload,
            SearchLifecycleTrigger::SettingsPoll,
            SearchLifecycleTrigger::WindowFocus,
            SearchLifecycleTrigger::AppShutdown,
        ] {
            let dec = sup
                .request_search_service(forbidden, "readme", true, 1000)
                .unwrap();
            assert!(!dec.allow_start_service, "触发源 {forbidden:?} 绝不能拉起搜索服务");
        }
        assert_eq!(sup.active_domain_count(), 0);

        // 显式用户呼出搜索并输入非空查询词时才放行拉起 Domain 5
        let allowed = sup
            .request_search_service(SearchLifecycleTrigger::ExplicitUserQuery, "tools", true, 1500)
            .unwrap();
        assert!(allowed.allow_start_service);
        assert_eq!(sup.active_domain_count(), 1);

        // 按需拉起 Domain 2 Main GPUI 并验证假死探活自愈与冷却防风暴
        let pid1 = sup
            .ensure_gpui_domain(SupervisedDomain::Domain2MainGpui, 10_000)
            .unwrap();
        // 3000ms 启动宽限期内跳过探活
        let (o_grace, _) = sup.guard_gpui_command_and_handoff(
            SupervisedDomain::Domain2MainGpui,
            "show",
            &json!({}),
            12_000,
        );
        assert_eq!(o_grace, HungCheckOutcome::WithinStartupGraceOrDormant);

        // 度过宽限期且健康 -> Healthy
        let (o_ok, _) = sup.guard_gpui_command_and_handoff(
            SupervisedDomain::Domain2MainGpui,
            "show",
            &json!({}),
            15_000,
        );
        assert_eq!(o_ok, HungCheckOutcome::Healthy);

        // 模拟实锤假死 -> 自动回收并拉起新 PID
        prober.hung.store(true, Ordering::Release);
        let (o_rec, _) = sup.guard_gpui_command_and_handoff(
            SupervisedDomain::Domain2MainGpui,
            "toggle",
            &json!({}),
            16_000,
        );
        let pid2 = match o_rec {
            HungCheckOutcome::Recovered { old_pid, new_pid } => {
                assert_eq!(old_pid, pid1);
                assert_ne!(new_pid, pid1);
                new_pid
            }
            other => panic!("预期自动恢复，实际得到: {other:?}"),
        };

        // 冷却期 15000ms 内再次假死（且需过 3000ms 新建连宽限期）必须被节流拦截
        let (o_cool, _) = sup.guard_gpui_command_and_handoff(
            SupervisedDomain::Domain2MainGpui,
            "show",
            &json!({}),
            20_000,
        );
        assert_eq!(o_cool, HungCheckOutcome::HungCooldownSuppressed { pid: pid2 });

        // Domain 3 WindowKit 默认全关不拉起；开启后按需拉起；30s 内意外退出 3 次立即熔断
        let act_off = sup
            .sync_window_kit_policy(false, WindowKitFeatures::default(), 21_000)
            .unwrap();
        assert_eq!(act_off, WindowKitDesiredAction::StayStopped);

        let act_on = sup
            .sync_window_kit_policy(
                true,
                WindowKitFeatures {
                    snap_zones: true,
                    ..Default::default()
                },
                22_000,
            )
            .unwrap();
        assert_eq!(act_on, WindowKitDesiredAction::LaunchManaged);
        assert!(matches!(
            sup.on_window_kit_unexpected_exit(23_000),
            Some(CrashRecoveryDecision::RestartAfterBackoff { attempt: 1, .. })
        ));
        assert!(matches!(
            sup.on_window_kit_unexpected_exit(24_000),
            Some(CrashRecoveryDecision::RestartAfterBackoff { attempt: 2, .. })
        ));
        assert!(matches!(
            sup.on_window_kit_unexpected_exit(25_000),
            Some(CrashRecoveryDecision::CircuitBreakerTripped { .. })
        ));

        // Domain 4 MediaWorker 按需生灭
        let mw_pid = sup.launch_media_worker("ocr", 26_000).unwrap();
        assert!(mw_pid >= 4000);
        assert!(sup.stop_media_worker());

        // 宿主停机回收 Domain 2/3/4，绝不强杀 Domain 5 搜索服务
        sup.shutdown_managed_domains();
        let terminated = spawner.terminated.lock().unwrap();
        assert!(!terminated
            .iter()
            .any(|(d, _)| *d == SupervisedDomain::Domain5SearchService));
    }

    #[test]
    fn duplex_pipe_host_session_and_worker_exe_constants_wire_correctly() {
        assert_eq!(
            SupervisedDomain::Domain3WindowKit.executable_name(),
            "Tools3000_Overlay.exe"
        );
        assert_eq!(
            SupervisedDomain::Domain4MediaWorker.executable_name(),
            "Tools3000_Worker.exe"
        );
        assert_eq!(
            SupervisedDomain::overlay_executable_name(),
            "Tools3000_Overlay.exe"
        );

        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kSupPipe_{}", std::process::id());
        ns.allow_scm_service = false;

        let spawner = Arc::new(MockSpawner::new());
        let prober = Arc::new(MockProber {
            hung: AtomicBool::new(false),
        });
        let shutdown = Arc::new(ProcessShutdownCoordinator::new());
        let data_dir = std::env::temp_dir().join(&ns.prefix);
        let sup = HostSupervisor::with_backends_and_data_dir(
            ns.clone(),
            PathBuf::from(r"C:\test\bin"),
            data_dir.clone(),
            Arc::clone(&spawner) as Arc<dyn ProcessSpawner>,
            Arc::clone(&prober) as Arc<dyn HungWindowProber>,
            shutdown,
        );

        let bridge = Arc::new(MessageBridge::new());
        let pid = sup
            .ensure_gpui_domain_with_bridge(
                SupervisedDomain::Domain2MainGpui,
                bridge,
                true,
                1000,
            )
            .unwrap();
        assert!(pid >= 4000);

        let prefix = sup
            .active_pipe_prefix(SupervisedDomain::Domain2MainGpui)
            .expect("active duplex pipe prefix must exist");
        let spawned = spawner.spawned.lock().unwrap();
        let spec = spawned.last().unwrap();
        assert_eq!(spec.data_dir, data_dir);
        assert!(!spec.allow_scm_service);
        assert_eq!(spec.pipe_prefix.as_deref(), Some(prefix.as_str()));
        assert!(spec.args.windows(2).any(|w| w == ["--role", "main"]));
        assert!(spec.args.windows(2).any(|w| w == ["--pipe", prefix.as_str()]));
        assert!(spec.args.windows(2).any(|w| w[0] == "--parent-pid"));
        assert!(spec.args.windows(2).any(|w| w == ["--app-dir", r"C:\test\bin"]));

        drop(spawned);
        let ov_pid = sup
            .ensure_overlay_domain_with_bridge(Arc::new(MessageBridge::new()), true, 2000)
            .unwrap();
        assert!(ov_pid >= 4000);
        let ov_prefix = sup
            .active_pipe_prefix(SupervisedDomain::Domain3WindowKit)
            .expect("active overlay duplex pipe prefix must exist");
        let ov_spawned = spawner.spawned.lock().unwrap();
        let ov_spec = ov_spawned.last().unwrap();
        assert_eq!(
            ov_spec.executable,
            PathBuf::from(r"C:\test\bin\Tools3000_Overlay.exe")
        );
        assert!(ov_spec.medium_il);
        assert!(ov_spec.args.iter().any(|a| a == "--managed"));
        assert!(ov_spec.args.windows(2).any(|w| w == ["--pipe", ov_prefix.as_str()]));
        drop(ov_spawned);

        sup.shutdown_managed_domains();
        assert!(sup.active_pipe_prefix(SupervisedDomain::Domain2MainGpui).is_none());
        assert!(sup.active_pipe_prefix(SupervisedDomain::Domain3WindowKit).is_none());
    }

    #[test]
    fn domain4_media_worker_requires_medium_il_while_search_service_stays_unmarked() {
        assert!(SupervisedDomain::Domain2MainGpui.requires_medium_il());
        assert!(SupervisedDomain::Domain3ClipboardGpui.requires_medium_il());
        assert!(SupervisedDomain::Domain3WindowKit.requires_medium_il());
        assert!(
            SupervisedDomain::Domain4MediaWorker.requires_medium_il(),
            "Domain4MediaWorker 必须在提权宿主下标记 requires_medium_il=true"
        );
        assert!(!SupervisedDomain::Domain5SearchService.requires_medium_il());

        let ns = RuntimeNamespace::from_lookup(|_| None);
        let sup = HostSupervisor::with_backends(
            ns,
            PathBuf::from(r"C:\test\bin"),
            Arc::new(MockSpawner::new()),
            Arc::new(MockProber {
                hung: AtomicBool::new(false),
            }),
            Arc::new(ProcessShutdownCoordinator::new()),
        );
        let mw_spec = sup.build_launch_spec(SupervisedDomain::Domain4MediaWorker, Some("shell-dialog"));
        assert!(mw_spec.medium_il);
        assert!(mw_spec.args.iter().any(|a| a == "--worker=shell-dialog"));

        let svc_spec = sup.build_launch_spec(SupervisedDomain::Domain5SearchService, None);
        assert!(!svc_spec.medium_il);
    }

    #[test]
    fn hung_recovery_rebuilds_duplex_pipe_preserves_pipe_arg_and_never_holds_lock_across_io() {
        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kSupLockSplit_{}", std::process::id());
        ns.allow_scm_service = false;

        struct ReentrantCheckSpawner {
            next_pid: AtomicU32,
            spawned: Mutex<Vec<ChildLaunchSpec>>,
            terminated: Mutex<Vec<(SupervisedDomain, u32)>>,
            supervisor: Mutex<Option<Arc<HostSupervisor>>>,
        }
        impl ProcessSpawner for ReentrantCheckSpawner {
            fn spawn(&self, spec: &ChildLaunchSpec) -> Result<u32, String> {
                if let Some(sup) = self.supervisor.lock().unwrap().as_ref() {
                    // 若调用方持 self.inner 锁跨越 spawn，此处的 snapshot_all_domains 将立即自锁死锁
                    let _ = sup.snapshot_all_domains();
                }
                self.spawned.lock().unwrap().push(spec.clone());
                Ok(self.next_pid.fetch_add(1, Ordering::SeqCst))
            }
            fn terminate(&self, domain: SupervisedDomain, pid: u32) -> bool {
                if let Some(sup) = self.supervisor.lock().unwrap().as_ref() {
                    // 若调用方持 self.inner 锁跨越 terminate，此处的 snapshot_all_domains 将立即自锁死锁
                    let _ = sup.snapshot_all_domains();
                }
                self.terminated.lock().unwrap().push((domain, pid));
                true
            }
        }

        struct ReentrantCheckProber {
            hung: AtomicBool,
            supervisor: Mutex<Option<Arc<HostSupervisor>>>,
        }
        impl HungWindowProber for ReentrantCheckProber {
            fn is_process_top_window_hung(&self, _pid: u32, _timeout: u32) -> bool {
                if let Some(sup) = self.supervisor.lock().unwrap().as_ref() {
                    // 若调用方持 self.inner 锁跨越 hung_prober，此处将立即自锁死锁
                    let _ = sup.snapshot_all_domains();
                }
                self.hung.load(Ordering::Acquire)
            }
        }

        let spawner = Arc::new(ReentrantCheckSpawner {
            next_pid: AtomicU32::new(6100),
            spawned: Mutex::new(Vec::new()),
            terminated: Mutex::new(Vec::new()),
            supervisor: Mutex::new(None),
        });
        let prober = Arc::new(ReentrantCheckProber {
            hung: AtomicBool::new(false),
            supervisor: Mutex::new(None),
        });
        let sup = Arc::new(HostSupervisor::with_backends(
            ns,
            PathBuf::from(r"C:\test\bin"),
            Arc::clone(&spawner) as Arc<dyn ProcessSpawner>,
            Arc::clone(&prober) as Arc<dyn HungWindowProber>,
            Arc::new(ProcessShutdownCoordinator::new()),
        ));
        *spawner.supervisor.lock().unwrap() = Some(Arc::clone(&sup));
        *prober.supervisor.lock().unwrap() = Some(Arc::clone(&sup));

        let bridge = Arc::new(MessageBridge::new());
        let pid1 = sup
            .ensure_gpui_domain_with_bridge(
                SupervisedDomain::Domain2MainGpui,
                bridge,
                true,
                1_000,
            )
            .unwrap();
        let prefix1 = sup
            .active_pipe_prefix(SupervisedDomain::Domain2MainGpui)
            .expect("initial pipe prefix must exist");

        // 1. Healthy 路径在无锁探测后绝不置冷却（后续假死必须立即可恢复）
        let (o_healthy, _) = sup.guard_gpui_command_and_handoff(
            SupervisedDomain::Domain2MainGpui,
            "show",
            &json!({}),
            5_000,
        );
        assert_eq!(o_healthy, HungCheckOutcome::Healthy);

        // 2. 实锤假死后：锁外 terminate(pid1)、重建新双工管道并携带 --pipe <prefix2> 拉起 pid2
        prober.hung.store(true, Ordering::Release);
        let (o_rec, fg) = sup.guard_gpui_command_and_handoff(
            SupervisedDomain::Domain2MainGpui,
            "show",
            &json!({}),
            6_000,
        );
        assert_eq!(
            o_rec,
            HungCheckOutcome::Recovered {
                old_pid: pid1,
                new_pid: pid1 + 1,
            }
        );
        let _ = fg;
        let prefix2 = sup
            .active_pipe_prefix(SupervisedDomain::Domain2MainGpui)
            .expect("rebuilt pipe prefix must exist");
        assert_ne!(prefix2, prefix1);
        let last_spec = spawner.spawned.lock().unwrap().last().unwrap().clone();
        assert_eq!(last_spec.pipe_prefix.as_deref(), Some(prefix2.as_str()));
        assert!(last_spec.args.windows(2).any(|w| w == ["--pipe", prefix2.as_str()]));

        // 3. 验证 stop_media_worker 与 WindowKit StopManaged 均在锁外调用 terminate（无重入死锁）
        let _ = sup.launch_media_worker("ocr", 7_000).unwrap();
        assert!(sup.stop_media_worker());
        let _ = sup
            .sync_window_kit_policy(
                true,
                WindowKitFeatures {
                    snap_zones: true,
                    ..Default::default()
                },
                7_500,
            )
            .unwrap();
        let _ = sup
            .sync_window_kit_policy(false, WindowKitFeatures::default(), 8_000)
            .unwrap();

        *spawner.supervisor.lock().unwrap() = None;
        *prober.supervisor.lock().unwrap() = None;
        sup.shutdown_managed_domains();
    }

    #[test]
    fn win32_process_spawner_lazily_reaps_exited_handles_and_unlocks_before_terminate() {
        let cmd_path = PathBuf::from(r"C:\Windows\System32\cmd.exe");
        if !cmd_path.is_file() {
            return;
        }
        let spawner = Win32ProcessSpawner::new();
        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kSpawnerReap_{}", std::process::id());
        let make_spec = |args: Vec<String>| ChildLaunchSpec {
            domain: SupervisedDomain::Domain4MediaWorker,
            executable: cmd_path.clone(),
            args,
            namespace_prefix: ns.prefix.clone(),
            data_dir: std::env::temp_dir(),
            allow_scm_service: false,
            pipe_prefix: None,
            parent_pid: std::process::id(),
            app_dir: PathBuf::from(r"C:\Windows\System32"),
            medium_il: false,
        };

        // 1. 拉起瞬间退出的短命进程，等待其退出后再次 spawn：旧句柄必须在插入前惰性回收
        let spec_fast = make_spec(vec!["/c".to_string(), "exit".to_string(), "0".to_string()]);
        let _pid1 = spawner.spawn(&spec_fast).unwrap();
        for _ in 0..40 {
            let exited = {
                let mut g = spawner.children.lock().unwrap();
                g.values_mut().all(|entry| entry.try_has_exited())
            };
            if exited {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        let pid2 = spawner.spawn(&spec_fast).unwrap();
        assert_eq!(spawner.tracked_child_count(), 1);
        assert!(spawner.terminate(SupervisedDomain::Domain4MediaWorker, pid2));
        assert_eq!(spawner.tracked_child_count(), 0);
    }
}
