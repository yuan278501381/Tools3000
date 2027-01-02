//! P1 窗口管理 (WindowKit) 统一控制中枢 (`window_manager_ctrl/`)。
//!
//! 1:1 复刻并超越原 C++ 最后一个正式版 (`9eec225`) 的 `WindowKitController.cpp`：
//! - 单一事实源配置读写 (`schema.rs`) + UI <-> Rust Schema v3 双向无损翻译；
//! - 14 项具名热键 + 0..9 布局数字热键 + P1 零阻塞输入仲裁桥接 (`hotkeys_and_hooks.rs`)；
//! - 全功能 RPC 闭环：`getSettings` / `updateSettings` / `execAction` / `startWorkspaceCapture` /
//!   `captureWorkspace` / `launchWorkspace` / `importPowerToysLayouts` / `previewBorderStyle` /
//!   `getRuntimeStats` / `auditBindings` / `cleanStaleBindings` / `createWorkspaceShortcut`；
//! - 全部 6 路 P3 -> P1 反向事件闭环：`workspaceCaptured` / `editorResult` / `dialogJump` /
//!   `quickSwitchBounds` / `openManager` / `runtimeState`，并协调设置窗自动隐藏与恢复。

pub mod hook_state;
pub mod hotkeys_and_hooks;
pub mod lifecycle;
pub mod schema;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};
use t3k_config::ConfigDomainSyncBridge;
use t3k_extension_sdk::{RpcError, RpcRequest};
use t3k_hooks::arbitrator::input_context_bits;
use t3k_ipc::{HostEnvelope, OutboundPriority};
use t3k_protocol::resolve_action_code;
use t3k_logging::{t3k_info, t3k_warn};
use t3k_system::fs_atomic::atomic_write_str;

use crate::compliance_guard::ComplianceGuard;
use crate::input_exec::monotonic_ms;
use crate::managed_registry::ResidentRole;
use crate::runtime_wiring::P1RuntimeCoordinator;
use crate::settings_compat_rpc::{
    enumerate_open_windows, enumerate_system_monitors, pid_working_set_bytes,
    query_virtual_desktops,
};
use crate::supervisor::resolve_host_bin_dir;

pub use self::hotkeys_and_hooks::{
    WindowManagerLiveState, sync_window_manager_hotkeys, wire_window_manager_input_slots,
};
pub use self::schema::{
    WINDOW_MANAGER_HOTKEY_SPECS, build_default_window_manager_settings, build_rust_runtime_payload,
    deep_merge_json, has_any_active_feature, load_normalized_wm_state,
    map_wm_config_key_to_hotkey_name, map_wm_hotkey_name_to_config_key,
    normalize_snapshot_monitors_for_ui, normalize_snap_zones_settings,
    normalize_workspace_app_for_ui, persist_normalized_wm_state, translate_rust_layout_to_ui,
    translate_ui_layout_to_rust,
};

static ONESHOT_SEQ: AtomicU64 = AtomicU64::new(1);
static SETTINGS_HIDDEN_FOR_CAPTURE: AtomicBool = AtomicBool::new(false);
static SETTINGS_HIDDEN_HWND: AtomicIsize = AtomicIsize::new(0);
static LAST_PUSHED_MUTED_FLAGS: AtomicU32 = AtomicU32::new(u32::MAX);

#[inline]
fn unix_now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[inline]
fn unix_now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

// ── 1. 设置窗隐藏/恢复协同（捕获实时工作区 & 全屏布局编辑器零遮挡）─────────

/// 尝试在进入实时捕获 / 全屏布局编辑器前隐藏可见的 GPUI 设置窗，并记录其 HWND 供结束后自动恢复。
fn hide_settings_window_for_overlay_session(coord: &P1RuntimeCoordinator) -> Option<isize> {
    let gpui_pid = coord.registry().resident_pid(ResidentRole::GpuiHost)?;
    let hwnd_raw = find_visible_settings_hwnd_for_pid(gpui_pid);
    if hwnd_raw == 0 {
        return None;
    }
    SETTINGS_HIDDEN_HWND.store(hwnd_raw, Ordering::Release);
    SETTINGS_HIDDEN_FOR_CAPTURE.store(true, Ordering::Release);
    // 先通知 GPUI 优雅隐窗，同时底层即时 SW_HIDE 保证捕获桌面瞬间零残影
    let _ = coord.registry().send_resident_envelope(
        ResidentRole::GpuiHost,
        &HostEnvelope::cmd("settings", "setHiddenForCapture", json!({ "hidden": true })),
        OutboundPriority::ControlHigh,
    );
    #[cfg(windows)]
    unsafe {
        use std::ffi::c_void;
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{IsWindow, SW_HIDE, ShowWindow};
        let h = HWND(hwnd_raw as *mut c_void);
        if IsWindow(Some(h)).as_bool() {
            let _ = ShowWindow(h, SW_HIDE);
        }
    }
    Some(hwnd_raw)
}

/// 捕获/全屏编辑结束或取消后自动恢复被隐藏的设置窗并置前。
fn restore_settings_window_after_overlay_session(coord: &P1RuntimeCoordinator) {
    let was_hidden = SETTINGS_HIDDEN_FOR_CAPTURE.swap(false, Ordering::AcqRel);
    let hwnd_raw = SETTINGS_HIDDEN_HWND.swap(0, Ordering::AcqRel);
    if !was_hidden && hwnd_raw == 0 {
        return;
    }
    #[cfg(windows)]
    if hwnd_raw != 0 {
        unsafe {
            use std::ffi::c_void;
            use windows::Win32::Foundation::HWND;
            use windows::Win32::UI::WindowsAndMessaging::{
                IsWindow, SW_SHOW, SetForegroundWindow, ShowWindow,
            };
            let h = HWND(hwnd_raw as *mut c_void);
            if IsWindow(Some(h)).as_bool() {
                let _ = ShowWindow(h, SW_SHOW);
                let _ = SetForegroundWindow(h);
            }
        }
    }
    let _ = coord.registry().grant_foreground_if_needed(ResidentRole::GpuiHost, false);
    let _ = coord.registry().send_resident_envelope(
        ResidentRole::GpuiHost,
        &HostEnvelope::cmd("settings", "setHiddenForCapture", json!({ "hidden": false })),
        OutboundPriority::ControlHigh,
    );
}

#[cfg(windows)]
fn find_visible_settings_hwnd_for_pid(target_pid: u32) -> isize {
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
    };
    use windows::core::BOOL;

    struct Ctx {
        pid: u32,
        found: isize,
    }
    unsafe extern "system" fn enum_proc(hwnd: HWND, lp: LPARAM) -> BOOL {
        let ctx = unsafe { &mut *(lp.0 as *mut Ctx) };
        if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
            return BOOL(1);
        }
        let mut pid = 0u32;
        unsafe {
            let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        if pid != ctx.pid {
            return BOOL(1);
        }
        let mut title_buf = [0u16; 128];
        let len = unsafe { GetWindowTextW(hwnd, &mut title_buf) };
        let title = if len > 0 {
            String::from_utf16_lossy(&title_buf[..len as usize]).to_ascii_lowercase()
        } else {
            String::new()
        };
        // 优先命中设置窗口标题，或作为该进程的首个可见顶层窗兜底
        if title.contains("tools3000") || title.contains("设置") || title.contains("settings") {
            ctx.found = hwnd.0 as isize;
            return BOOL(0);
        }
        if ctx.found == 0 {
            ctx.found = hwnd.0 as isize;
        }
        BOOL(1)
    }
    let mut ctx = Ctx {
        pid: target_pid,
        found: 0,
    };
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM((&mut ctx as *mut Ctx) as isize));
    }
    ctx.found
}

#[cfg(not(windows))]
fn find_visible_settings_hwnd_for_pid(_target_pid: u32) -> isize {
    0
}

// ── 2. 配置推送与常驻保活协调 ────────────────────────────────────────────────

/// 将归一化并精确翻译为 Rust Schema v3 的窗口管理配置推送至活跃 P3 `OverlayHost`。
pub fn push_window_manager_config_to_overlay(coord: &P1RuntimeCoordinator) {
    let (enabled, settings) = load_normalized_wm_state(coord.config_store());
    WindowManagerLiveState::global().refresh_from_settings(enabled, &settings);
    sync_searchable_workspaces_to_search(coord);
    LAST_PUSHED_MUTED_FLAGS.store(u32::MAX, Ordering::Release);

    if coord
        .registry()
        .resident_pid(ResidentRole::OverlayHost)
        .is_none()
    {
        return;
    }
    let bits = coord.arbitrator().context_bits();
    let fs_muted = (bits & input_context_bits::FULLSCREEN) != 0;
    let remote_muted = (bits & input_context_bits::REMOTE_SESSION) != 0;
    let log_dir = coord.data_dir().join("logs").display().to_string();
    let payload = build_rust_runtime_payload(coord.config_store(), &log_dir, fs_muted, remote_muted);
    let _ = coord.registry().send_resident_envelope(
        ResidentRole::OverlayHost,
        &HostEnvelope::cmd(
            "windowManager",
            "syncConfig",
            json!({ "configJson": payload.to_string(), "config": payload }),
        ),
        OutboundPriority::ControlHigh,
    );
}

/// 将 `/windowManager/settings/workspaces/items` 实时同步至全局搜索离线目录，
/// 1:1 复刻正式版 `listSearchableWorkspacesJson` 能力（支持拼音搜索工作区并经 `ws://<id>` 一键拉起）。
pub fn sync_searchable_workspaces_to_search(coord: &P1RuntimeCoordinator) {
    let (enabled, settings) = load_normalized_wm_state(coord.config_store());
    let ws_enabled = enabled
        && settings
            .pointer("/features/workspaces")
            .and_then(Value::as_bool)
            .unwrap_or(false);
    let mut entries = Vec::new();
    if ws_enabled
        && let Some(items) = settings
            .pointer("/workspaces/items")
            .and_then(Value::as_array)
    {
        for item in items {
            let id = item
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            let name = item
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if id.is_empty() || name.is_empty() {
                continue;
            }
            let apps = item
                .get("apps")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let names: Vec<String> = apps
                .iter()
                .filter_map(|a| {
                    a.get("appName")
                        .or_else(|| a.get("name"))
                        .or_else(|| a.get("processName"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                })
                .take(4)
                .collect();
            entries.push(t3k_search::SearchableWorkspaceEntry {
                id: id.to_string(),
                name: name.to_string(),
                app_count: apps.len(),
                app_summary: names.join(", "),
            });
        }
    }
    coord.sync_searchable_workspaces(entries);
}

/// 仅当全屏或远控静音位发生变化时增量推送 `windowManager.setMutedFlags` 至 P3，零冗余 IPC。
pub fn sync_window_manager_muted_flags(
    coord: &P1RuntimeCoordinator,
    fullscreen: bool,
    remote: bool,
) {
    let bits: u32 = (if fullscreen { 1 << 0 } else { 0 }) | (if remote { 1 << 1 } else { 0 });
    let prev = LAST_PUSHED_MUTED_FLAGS.swap(bits, Ordering::AcqRel);
    if prev == bits {
        return;
    }
    if coord
        .registry()
        .resident_pid(ResidentRole::OverlayHost)
        .is_none()
    {
        return;
    }
    let _ = coord.registry().send_resident_envelope(
        ResidentRole::OverlayHost,
        &HostEnvelope::cmd(
            "windowManager",
            "setMutedFlags",
            json!({
                "flags": bits,
                "fullscreen": fullscreen,
                "remote": remote,
            }),
        ),
        OutboundPriority::ControlHigh,
    );
}

/// 启动时与设置保存时调用：若窗口管理已开启且至少有 1 项子功能激活，自动拉起常驻 `OverlayHost` 并同步配置与热键。
pub fn reconcile_window_manager_runtime(coord: &Arc<P1RuntimeCoordinator>) {
    sync_window_manager_hotkeys(coord);
    let (enabled, settings) = load_normalized_wm_state(coord.config_store());
    if !coord.is_probe_mode() && has_any_active_feature(enabled, &settings) {
        if coord
            .registry()
            .resident_pid(ResidentRole::OverlayHost)
            .is_none()
        {
            let reg = Arc::clone(coord.registry());
            let br = Arc::clone(coord.bridge());
            let c_bg = Arc::clone(coord);
            let ts = monotonic_ms();
            let _ = std::thread::Builder::new()
                .name("t3k-wm-ensure-overlay".to_string())
                .spawn(move || {
                    if reg
                        .ensure_resident(ResidentRole::OverlayHost, Some(br), None, true, ts)
                        .is_ok()
                    {
                        push_window_manager_config_to_overlay(&c_bg);
                    }
                });
        } else {
            push_window_manager_config_to_overlay(coord);
        }
    } else {
        push_window_manager_config_to_overlay(coord);
    }
}

/// 广播 `windowManager:stateChanged` 给 GPUI 设置页实时刷新。
fn push_state_changed_to_gpui(coord: &P1RuntimeCoordinator) {
    if coord
        .registry()
        .resident_pid(ResidentRole::GpuiHost)
        .is_none()
    {
        return;
    }
    let resp = build_get_settings_response(coord);
    let _ = coord.registry().send_resident_envelope(
        ResidentRole::GpuiHost,
        &HostEnvelope::event("settings", "windowManager:stateChanged", resp),
        OutboundPriority::Normal,
    );
}

// ── 3. 运行时统计与 `getSettings` / `updateSettings` ─────────────────────────

pub fn build_runtime_stats(coord: &P1RuntimeCoordinator) -> Value {
    let (enabled, settings) = load_normalized_wm_state(coord.config_store());
    let overlay_pid = coord.registry().resident_pid(ResidentRole::OverlayHost);
    let overlay_ws = overlay_pid.map(pid_working_set_bytes).unwrap_or(0);
    let installed = resolve_host_bin_dir()
        .join("Tools3000_Overlay.exe")
        .is_file();
    let monitors = enumerate_system_monitors();
    let vds = query_virtual_desktops();
    let layouts_cnt = settings
        .pointer("/snapZones/layouts")
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);
    let ws_cnt = settings
        .pointer("/workspaces/items")
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);
    let active_features: Vec<String> = settings
        .get("features")
        .and_then(Value::as_object)
        .map(|f| {
            f.iter()
                .filter(|(_, v)| v.as_bool().unwrap_or(false))
                .map(|(k, _)| k.clone())
                .collect()
        })
        .unwrap_or_default();

    let live = WindowManagerLiveState::global();
    let snap = coord.ledger().snapshot();
    let pinned_cnt = (live.pinned_count() as usize).max(snap.always_on_top_hwnds.len());
    let tray_cnt = (live.tray_minimized_count() as usize).max(snap.tray_minimized_hwnds.len());
    let running = overlay_pid.is_some() && enabled && !active_features.is_empty();

    json!({
        "installed": installed,
        "running": running,
        "pid": overlay_pid.unwrap_or(0),
        "workingSetBytes": overlay_ws,
        "workingSetMb": (overlay_ws as f64) / (1024.0 * 1024.0),
        "managedWindows": pinned_cnt + tray_cnt,
        "pinnedCount": pinned_cnt,
        "alwaysOnTopCount": pinned_cnt,
        "trayMinimizedCount": tray_cnt,
        "activeFeatures": active_features,
        "activeProfiles": layouts_cnt + ws_cnt,
        "layoutCount": layouts_cnt,
        "workspaceCount": ws_cnt,
        "monitorCount": monitors.len(),
        "virtualDesktopCount": vds.get("count").and_then(Value::as_u64).unwrap_or(1),
        "circuitBreakerTripped": false,
    })
}

pub fn build_get_settings_response(coord: &P1RuntimeCoordinator) -> Value {
    let (enabled, settings) = load_normalized_wm_state(coord.config_store());
    let stats = build_runtime_stats(coord);
    json!({
        "enabled": enabled,
        "running": stats.get("running").and_then(Value::as_bool).unwrap_or(false),
        "exeAvailable": stats.get("installed").and_then(Value::as_bool).unwrap_or(false),
        "circuitBreakerTripped": false,
        "runtimeStats": stats,
        "settings": settings,
    })
}

/// 1:1 对齐 C++ `WindowKitController::updateSettings`：深合并、联级 `zoneGap`、热键同步、唤醒并推送配置。
pub fn update_window_manager_settings(
    coord: &Arc<P1RuntimeCoordinator>,
    comp: &ComplianceGuard,
    sync: &ConfigDomainSyncBridge,
    params: &Value,
) -> Result<Value, RpcError> {
    if let Err(err) = comp.check_write_pointer("/windowManager") {
        comp.record_audit("windowManager.updateSettings", "/windowManager", err.error_code(), "L2");
        return Err(RpcError::new(err.error_code(), err.to_string()));
    }

    let (mut enabled, mut settings) = load_normalized_wm_state(coord.config_store());
    if let Some(en) = params.get("enabled").and_then(Value::as_bool) {
        enabled = en;
    }

    let submitted_sz = params
        .pointer("/settings/snapZones")
        .or_else(|| params.get("snapZones"))
        .filter(|v| v.is_object());
    let snap_layouts_submitted = submitted_sz
        .and_then(|s| s.get("layouts"))
        .is_some_and(Value::is_array);

    if let Some(patch) = params.get("settings").filter(|v| v.is_object()) {
        deep_merge_json(&mut settings, patch);
    } else if let Some(obj) = params.as_object() {
        for (k, v) in obj {
            if k == "enabled" {
                continue;
            }
            if v.is_object()
                && let Some(dst) = settings.get_mut(k)
            {
                deep_merge_json(dst, v);
            }
        }
    }

    if let Some(sz_sub) = submitted_sz
        && let Some(mb_sub) = sz_sub.get("monitorBindings").and_then(Value::as_object)
        && let Some(mb_dst) = settings
            .pointer_mut("/snapZones/monitorBindings")
            .and_then(Value::as_object_mut)
    {
        let replace_all = mb_sub.is_empty()
            || sz_sub
                .get("replaceMonitorBindings")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            || params
                .get("replaceMonitorBindings")
                .and_then(Value::as_bool)
                .unwrap_or(false);
        if replace_all {
            mb_dst.retain(|k, _| mb_sub.get(k).is_some_and(|v| !v.is_null()));
        }
        mb_dst.retain(|_, v| {
            v.as_str()
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false)
        });
    }

    let submitted_qs = params
        .pointer("/settings/quickSwitch")
        .or_else(|| params.get("quickSwitch"))
        .and_then(Value::as_object);
    if let Some(qs_sub) = submitted_qs
        && qs_sub
            .get("resetCustomBounds")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        && let Some(qs_dst) = settings
            .pointer_mut("/quickSwitch")
            .and_then(Value::as_object_mut)
    {
        for key in [
            "customBounds",
            "customRelRect",
            "customWidthDip",
            "customHeightDip",
            "customMonitorId",
            "resetCustomBounds",
        ] {
            qs_dst.remove(key);
        }
    }

    if snap_layouts_submitted && let Some(sz) = settings.get_mut("snapZones") {
        normalize_snap_zones_settings(sz, true);
    }

    // 仅提交全局 zoneGap 而未整批提交 layouts 时，同步写入全部开启间距的布局 gap
    if let Some(sz_sub) = submitted_sz
        && !snap_layouts_submitted
        && let Some(g) = sz_sub.get("zoneGap").and_then(Value::as_i64)
        && (0..=64).contains(&g)
        && let Some(lays) = settings
            .pointer_mut("/snapZones/layouts")
            .and_then(Value::as_array_mut)
    {
        for lay in lays {
            if lay
                .get("showSpacing")
                .and_then(Value::as_bool)
                .unwrap_or(true)
                && let Some(lo) = lay.as_object_mut()
            {
                lo.insert("gap".to_string(), json!(g));
            }
        }
    }

    persist_normalized_wm_state(coord.config_store(), Some(sync), enabled, &settings)
        .map_err(|e| RpcError::new("CONFIG_SET_FAILED", e))?;
    comp.record_audit("windowManager.updateSettings", "/windowManager", "ok", "L2");

    reconcile_window_manager_runtime(coord);
    push_state_changed_to_gpui(coord);

    let mut resp = build_get_settings_response(coord);
    if let Some(obj) = resp.as_object_mut() {
        obj.insert("success".to_string(), json!(true));
    }
    Ok(resp)
}

// ── 4. 交互动作执行 (`execAction` / `startWorkspaceCapture` / `launchWorkspace`) ──

fn ensure_feature_enabled_for_interactive_action(
    coord: &Arc<P1RuntimeCoordinator>,
    feature_key: &str,
) -> bool {
    let (mut enabled, mut settings) = load_normalized_wm_state(coord.config_store());
    let feat_already = settings
        .pointer(&format!("/features/{feature_key}"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if enabled && feat_already {
        return false;
    }
    enabled = true;
    if let Some(fobj) = settings.get_mut("features").and_then(Value::as_object_mut) {
        fobj.insert(feature_key.to_string(), json!(true));
    }
    let _ = persist_normalized_wm_state(coord.config_store(), None, enabled, &settings);
    sync_window_manager_hotkeys(coord);
    push_state_changed_to_gpui(coord);
    true
}

fn required_feature_for_action_code(code: usize, payload: &Value) -> Option<&'static str> {
    match code {
        // open_workspace_hub / launch_workspace / launch_workspace_item / start_workspace_capture / capture_workspace
        16 | 17 | 22 | 25 | 26 => Some("workspaces"),
        // show_zones_preview / open_layout_editor / open_layout_editor_direct / apply_layout_hotkey_digit / apply_layout_by_id
        18 | 19 | 20 | 24 | 21 => Some("snapZones"),
        // open_quick_switch
        15 => Some("quickSwitch"),
        // rescue_offscreen / restore_all_tray
        11 | 13 => Some("multiMonitor"),
        // preview_border_style
        23 => {
            let kind = payload.get("kind").and_then(Value::as_str).unwrap_or("");
            if kind == "alwaysOnTop" || kind == "pin" {
                Some("alwaysOnTop")
            } else {
                Some("focusBorder")
            }
        }
        _ => None,
    }
}

/// 统一执行窗口管理动作（支持设置页按钮、全局热键、`--launch-workspace` 快捷方式与动作流）。
pub fn exec_window_manager_action(
    coord: &Arc<P1RuntimeCoordinator>,
    action: &str,
    mut payload: Value,
    from_interactive_ui: bool,
) -> Result<Value, RpcError> {
    let code = resolve_action_code(action).unwrap_or(0);
    if code == 0 && action.trim().is_empty() {
        return Err(RpcError::new("INVALID_PARAMS", "missing 'action'"));
    }

    if !payload.is_object() {
        payload = json!({});
    }

    // 交互式入口自动激活对应功能开关（1:1 对齐 C++ ensureFeatureEnabledForInteractiveAction）
    if from_interactive_ui
        && let Some(feat_key) = required_feature_for_action_code(code, &payload)
    {
        let _ = ensure_feature_enabled_for_interactive_action(coord, feat_key);
    }

    // 呼出工作区快捷中枢前在现场捕捉前台窗口与文件对话框上下文（支持文件对话框一键跳转目录）
    if (code == 25 || action == "open_workspace_hub" || action == "openWorkspaceHub")
        && let Some((fg_raw, is_dlg, proc_name)) = inspect_foreground_for_workspace_hub(coord)
        && let Some(obj) = payload.as_object_mut()
    {
        obj.entry("prevHwnd".to_string()).or_insert_with(|| json!(fg_raw));
        obj.entry("isFileDialog".to_string()).or_insert_with(|| json!(is_dlg));
        obj.entry("targetProcessName".to_string())
            .or_insert_with(|| json!(proc_name));
    }

    // 进入实时工作区捕获或全屏/桌面布局编辑器时，先隐藏设置窗避免遮挡桌面并记录恢复句柄
    let needs_hide_settings = matches!(
        action,
        "start_workspace_capture"
            | "startWorkspaceCapture"
            | "open_layout_editor"
            | "openLayoutEditor"
            | "open_layout_hub"
            | "openLayoutHub"
            | "open_layout_editor_direct"
            | "openLayoutEditorDirect"
    ) || matches!(code, 19 | 21 | 22);
    if needs_hide_settings
        && let Some(hidden_hwnd) = hide_settings_window_for_overlay_session(coord)
        && let Some(obj) = payload.as_object_mut()
    {
        obj.entry("restoreSettingsHwnd".to_string())
            .or_insert_with(|| json!(hidden_hwnd));
    }

    // 启动工作区时记录 lastLaunchedAt 时间戳并写回配置
    if matches!(action, "launch_workspace" | "launchWorkspace") || code == 17 {
        let ws_id = payload
            .get("workspaceId")
            .or_else(|| payload.get("id"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if !ws_id.is_empty() {
            touch_workspace_last_launched(coord, &ws_id);
        }
    }

    if let Some(obj) = payload.as_object_mut() {
        obj.insert("action".to_string(), json!(action));
        obj.insert("actionCode".to_string(), json!(code));
        let lang = coord
            .config_store()
            .get_or("/general/language", "auto".to_string());
        obj.entry("uiLang".to_string()).or_insert_with(|| json!(lang));
    }

    // 确保 P3 OverlayHost 已拉起且收到最新翻译后的 Schema v3 配置（彻底消除冷启空配置导致无反应！）
    let preserve_focus = !matches!(
        action,
        "start_workspace_capture"
            | "startWorkspaceCapture"
            | "open_layout_editor"
            | "openLayoutEditor"
            | "open_layout_hub"
            | "openLayoutHub"
            | "open_layout_editor_direct"
            | "openLayoutEditorDirect"
            | "open_workspace_hub"
            | "openWorkspaceHub"
            | "open_quick_switch"
            | "openQuickSwitch"
    );
    let was_dormant = coord
        .registry()
        .resident_pid(ResidentRole::OverlayHost)
        .is_none();
    if was_dormant {
        let _ = coord.registry().ensure_resident(
            ResidentRole::OverlayHost,
            Some(Arc::clone(coord.bridge())),
            None,
            preserve_focus,
            monotonic_ms(),
        );
    }
    if !preserve_focus {
        let _ = coord
            .registry()
            .grant_foreground_if_needed(ResidentRole::OverlayHost, false);
    }
    push_window_manager_config_to_overlay(coord);

    let sent = coord.registry().send_resident_envelope(
        ResidentRole::OverlayHost,
        &HostEnvelope::cmd("windowManager", "execAction", payload),
        OutboundPriority::ControlHigh,
    );
    Ok(json!({
        "success": sent,
        "action": action,
        "actionCode": code,
        "delivered": sent,
    }))
}

fn touch_workspace_last_launched(coord: &P1RuntimeCoordinator, ws_id: &str) {
    let (enabled, mut settings) = load_normalized_wm_state(coord.config_store());
    let mut touched = false;
    if let Some(items) = settings
        .pointer_mut("/workspaces/items")
        .and_then(Value::as_array_mut)
    {
        for item in items {
            if item.get("id").and_then(Value::as_str) == Some(ws_id)
                && let Some(obj) = item.as_object_mut()
            {
                obj.insert("lastLaunchedAt".to_string(), json!(unix_now_secs()));
                touched = true;
                break;
            }
        }
    }
    if touched {
        let _ = persist_normalized_wm_state(coord.config_store(), None, enabled, &settings);
        push_state_changed_to_gpui(coord);
    }
}

fn inspect_foreground_for_workspace_hub(
    coord: &P1RuntimeCoordinator,
) -> Option<(isize, bool, String)> {
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, IsWindow};
        let fg = unsafe { GetForegroundWindow() };
        if fg.0.is_null() || !unsafe { IsWindow(Some(fg)).as_bool() } {
            return None;
        }
        let raw = fg.0 as isize;
        let resp = coord.bridge().dispatch_sync(RpcRequest {
            method: "dialog.inspectWindow".to_string(),
            trace_id: "wm-ws-hub-inspect".to_string(),
            payload: json!({ "hwnd": raw }),
        });
        if resp.ok
            && let Some(ref res) = resp.data
        {
            let is_dlg = res
                .get("isFileDialog")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let proc_name = res
                .get("processName")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            return Some((raw, is_dlg, proc_name));
        }
        let is_dlg = is_likely_file_dialog_fallback_win32(fg);
        let proc_name = coord.foreground_process_name();
        Some((raw, is_dlg, proc_name))
    }
    #[cfg(not(windows))]
    {
        let _ = coord;
        None
    }
}

#[cfg(windows)]
fn is_likely_file_dialog_fallback_win32(hwnd: windows::Win32::Foundation::HWND) -> bool {
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{EnumChildWindows, GetClassNameW};
    use windows::core::BOOL;

    let mut cls = [0u16; 64];
    let len = unsafe { GetClassNameW(hwnd, &mut cls) };
    if len <= 0 || String::from_utf16_lossy(&cls[..len as usize]) != "#32770" {
        return false;
    }
    unsafe extern "system" fn child_proc(child: HWND, lp: LPARAM) -> BOOL {
        let mut buf = [0u16; 64];
        let n = unsafe { GetClassNameW(child, &mut buf) };
        if n > 0 {
            let s = String::from_utf16_lossy(&buf[..n as usize]);
            if s == "SHELLDLL_DefView" || s == "DirectUIHWND" {
                unsafe {
                    *(lp.0 as *mut bool) = true;
                }
                return BOOL(0);
            }
        }
        BOOL(1)
    }
    let mut found = false;
    unsafe {
        let _ = EnumChildWindows(
            Some(hwnd),
            Some(child_proc),
            LPARAM((&mut found as *mut bool) as isize),
        );
    }
    found
}

// ── 5. 立即快照捕获 (`windowManager.captureWorkspace`) ───────────────────────

/// 1:1 对齐 C++ `WindowKitController::captureWorkspaceJson`：
/// 优先调用 `Tools3000_Overlay.exe --capture-workspace <out> --config <cfg>` 跑真正深度桌面快照引擎
///（完整采出真实图标 `iconDataUrl`、IDE 项目目录/文件夹、多屏相对坐标、虚拟桌面与当前布局绑定），
/// 并原子写入 `/windowManager/settings/workspaces/items` 单一事实源。
pub fn capture_workspace_snapshot(
    coord: &Arc<P1RuntimeCoordinator>,
    name: &str,
) -> Result<Value, RpcError> {
    let seq = ONESHOT_SEQ.fetch_add(1, Ordering::Relaxed);
    let ts = unix_now_ms();
    let cfg_dir = coord.data_dir().join("config");
    let _ = std::fs::create_dir_all(&cfg_dir);
    let runtime_cfg_path = cfg_dir.join(format!("wk_rt_cap_{ts}_{seq}.json"));
    let out_path = cfg_dir.join(format!("wk_capture_{ts}_{seq}.json"));

    let log_dir = coord.data_dir().join("logs").display().to_string();
    let runtime_payload = build_rust_runtime_payload(coord.config_store(), &log_dir, false, false);
    let _ = atomic_write_str(&runtime_cfg_path, &runtime_payload.to_string());

    let overlay_exe = resolve_host_bin_dir().join("Tools3000_Overlay.exe");
    let mut parsed_data: Option<Value> = None;
    if overlay_exe.is_file() {
        parsed_data = run_overlay_one_shot_capture(&overlay_exe, &out_path, &runtime_cfg_path);
    }
    let _ = std::fs::remove_file(&runtime_cfg_path);
    let _ = std::fs::remove_file(&out_path);

    let (apps, monitors, bound_layout_id, desktop_id, desktop_name) =
        if let Some(data) = parsed_data {
            let raw_apps = data
                .get("apps")
                .or_else(|| data.get("windows"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let apps: Vec<Value> = raw_apps
                .iter()
                .filter(|w| w.is_object())
                .enumerate()
                .map(|(i, w)| normalize_workspace_app_for_ui(w, i))
                .collect();
            let monitors = normalize_snapshot_monitors_for_ui(data.get("monitors"));
            let bound = data
                .get("boundLayoutId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let did = data
                .get("desktopId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let dname = data
                .get("desktopName")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            (apps, monitors, bound, did, dname)
        } else {
            // 离线单测或二进制不可用时的保底回退
            let raw_wins = enumerate_open_windows();
            let apps: Vec<Value> = raw_wins
                .iter()
                .enumerate()
                .map(|(i, w)| normalize_workspace_app_for_ui(w, i))
                .collect();
            let mons = Value::Array(enumerate_system_monitors());
            (apps, mons, String::new(), String::new(), String::new())
        };

    let ws_id = format!("ws-{ts}");
    let ws_name = if name.trim().is_empty() {
        format!("Workspace {}", ts % 1000)
    } else {
        name.trim().to_string()
    };
    let workspace = json!({
        "id": ws_id,
        "name": ws_name,
        "boundLayoutId": bound_layout_id,
        "desktopId": desktop_id,
        "desktopName": desktop_name,
        "moveExistingWindows": true,
        "unrelatedAction": "keep",
        "createDesktopShortcut": false,
        "apps": apps,
    });

    // 持久化至单一事实源 /windowManager/settings/workspaces/items
    let (enabled, mut settings) = load_normalized_wm_state(coord.config_store());
    if let Some(items) = settings
        .pointer_mut("/workspaces/items")
        .and_then(Value::as_array_mut)
    {
        items.push(workspace.clone());
    }
    persist_normalized_wm_state(coord.config_store(), None, enabled, &settings)
        .map_err(|e| RpcError::new("CONFIG_SET_FAILED", e))?;
    push_window_manager_config_to_overlay(coord);
    push_state_changed_to_gpui(coord);

    Ok(json!({
        "success": true,
        "monitors": monitors,
        "workspace": workspace,
    }))
}

fn run_overlay_one_shot_capture(
    overlay_exe: &PathBuf,
    out_path: &PathBuf,
    cfg_path: &PathBuf,
) -> Option<Value> {
    #[cfg(windows)]
    use std::os::windows::process::CommandExt;

    let mut cmd = Command::new(overlay_exe);
    cmd.arg("--capture-workspace")
        .arg(out_path)
        .arg("--config")
        .arg(cfg_path);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let mut child = cmd.spawn().ok()?;
    let deadline = std::time::Instant::now() + Duration::from_millis(6000);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return None;
                }
                break;
            }
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    t3k_warn!("窗口管理一键工作区快照子进程超时 (6000ms)，已终止");
                    return None;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => return None,
        }
    }
    let raw = std::fs::read_to_string(out_path).ok()?;
    serde_json::from_str::<Value>(&raw).ok()
}

// ── 6. 全部 6 路 P3 -> P1 反向事件闭环 ──────────────────────────────────────

/// 处理来自 P3 `Tools3000_Overlay.exe` 的全部窗口管理反向事件。
pub fn handle_overlay_window_manager_event(
    coord: &Arc<P1RuntimeCoordinator>,
    method: &str,
    payload: &Value,
    now_ms: u64,
) {
    match method {
        "runtimeState" => {
            WindowManagerLiveState::global()
                .apply_overlay_runtime_state(payload, coord.arbitrator());
        }
        "alwaysOnTopResult" => {
            handle_always_on_top_result_event(coord, payload);
        }
        "workspaceCaptured" => {
            handle_workspace_captured_event(coord, payload);
        }
        "editorResult" => {
            handle_editor_result_event(coord, payload);
        }
        "dialogJump" => {
            handle_dialog_jump_event(coord, payload);
        }
        "quickSwitchBounds" => {
            handle_quick_switch_bounds_event(coord, payload);
        }
        "openManager" => {
            let sub_tab = payload
                .get("tab")
                .or_else(|| payload.get("subTab"))
                .and_then(Value::as_str)
                .unwrap_or("workspaces");
            let _ = coord.registry().ensure_resident(
                ResidentRole::GpuiHost,
                Some(Arc::clone(coord.bridge())),
                None,
                false,
                now_ms,
            );
            let _ = coord
                .registry()
                .grant_foreground_if_needed(ResidentRole::GpuiHost, false);
            let _ = coord.registry().send_resident_envelope(
                ResidentRole::GpuiHost,
                &HostEnvelope::cmd(
                    "settings",
                    "navigate",
                    json!({ "page": "window_manager", "subTab": sub_tab }),
                ),
                OutboundPriority::ControlHigh,
            );
        }
        _ => {}
    }
}

/// 格式化 `alwaysOnTopResult` 状态码轻提示文案（严格零 Emoji，按语言自适应简体中文 / 英文）。
pub(crate) fn format_always_on_top_toast_text(code: u64, ui_lang: &str) -> Option<&'static str> {
    let is_zh = ui_lang.is_empty()
        || ui_lang.eq_ignore_ascii_case("auto")
        || ui_lang.to_ascii_lowercase().starts_with("zh");
    match (code, is_zh) {
        (1, true) => Some("已置顶当前窗口"),
        (1, false) => Some("Window pinned on top"),
        (2, true) => Some("已取消窗口置顶"),
        (2, false) => Some("Window unpinned"),
        (3, true) => Some("置顶失败：目标窗口需要管理员权限"),
        (3, false) => Some("Pin failed: target window requires administrator privileges"),
        (4, true) => Some("已取消全部窗口置顶"),
        (4, false) => Some("Unpinned all windows"),
        _ => None,
    }
}

fn handle_always_on_top_result_event(coord: &P1RuntimeCoordinator, payload: &Value) {
    let code = payload.get("code").and_then(Value::as_u64).unwrap_or(0);
    let hwnd = payload
        .get("hwnd")
        .and_then(Value::as_i64)
        .filter(|&v| v > 0)
        .map(|v| v as usize)
        .unwrap_or(0);
    let now_ms = unix_now_ms();
    match code {
        1 if hwnd != 0 => {
            coord.ledger().set_always_on_top(
                crate::pin_session_ssot::AlwaysOnTopRecord {
                    hwnd,
                    opacity: 1.0,
                    title: payload
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                },
                true,
                now_ms,
            );
        }
        2 if hwnd != 0 => {
            coord.ledger().set_always_on_top(
                crate::pin_session_ssot::AlwaysOnTopRecord {
                    hwnd,
                    opacity: 1.0,
                    title: String::new(),
                },
                false,
                now_ms,
            );
        }
        4 => {
            let _ = coord.ledger().clear_all_always_on_top(now_ms);
        }
        _ => {}
    }
    let ui_lang = coord
        .config_store()
        .get_value("/general/language")
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default();
    let Some(text) = format_always_on_top_toast_text(code, &ui_lang) else {
        return;
    };
    let _ = coord.registry().send_resident_envelope(
        ResidentRole::OverlayHost,
        &HostEnvelope::cmd("toast", "show", json!({ "text": text })),
        OutboundPriority::Normal,
    );
}

/// 1:1 对齐 C++ `WindowKitController::handleWorkspaceCaptureResult`：
/// 解析 `snapshot`（或结果文件）、归一化条目、原子落盘至 `/windowManager/settings/workspaces/items`、
/// 同步回推 P3、恢复设置窗并向 GPUI 广播标准 `{ captured, workspace, monitors, updatedExisting }`。
fn handle_workspace_captured_event(coord: &Arc<P1RuntimeCoordinator>, payload: &Value) {
    let captured = payload
        .get("captured")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let restore_settings = payload
        .get("restoreSettings")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let result_path = payload
        .get("resultPath")
        .and_then(Value::as_str)
        .map(PathBuf::from);

    if !captured {
        if let Some(ref p) = result_path {
            let _ = std::fs::remove_file(p);
        }
        if restore_settings {
            restore_settings_window_after_overlay_session(coord);
        }
        if coord
            .registry()
            .resident_pid(ResidentRole::GpuiHost)
            .is_some()
        {
            let _ = coord.registry().send_resident_envelope(
                ResidentRole::GpuiHost,
                &HostEnvelope::event(
                    "settings",
                    "windowManager:workspaceCaptured",
                    json!({ "captured": false }),
                ),
                OutboundPriority::ControlHigh,
            );
        }
        return;
    }

    let snapshot_opt = payload
        .get("snapshot")
        .filter(|v| v.is_object())
        .cloned()
        .or_else(|| {
            result_path
                .as_ref()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        });
    if let Some(ref p) = result_path {
        let _ = std::fs::remove_file(p);
    }

    let Some(parsed) = snapshot_opt else {
        t3k_warn!("收到 workspaceCaptured(captured=true) 但快照内容为空");
        if restore_settings {
            restore_settings_window_after_overlay_session(coord);
        }
        if coord
            .registry()
            .resident_pid(ResidentRole::GpuiHost)
            .is_some()
        {
            let _ = coord.registry().send_resident_envelope(
                ResidentRole::GpuiHost,
                &HostEnvelope::event(
                    "settings",
                    "windowManager:workspaceCaptured",
                    json!({ "captured": false }),
                ),
                OutboundPriority::ControlHigh,
            );
        }
        return;
    };

    let raw_apps = parsed
        .get("apps")
        .or_else(|| parsed.get("windows"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let apps: Vec<Value> = raw_apps
        .iter()
        .filter(|w| w.is_object())
        .enumerate()
        .map(|(i, w)| normalize_workspace_app_for_ui(w, i))
        .collect();
    let monitors = normalize_snapshot_monitors_for_ui(parsed.get("monitors"));

    let target_ws_id = parsed
        .get("targetWorkspaceId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let ts = unix_now_ms();
    let ws_id = if target_ws_id.is_empty() {
        format!("ws-{ts}")
    } else {
        target_ws_id.clone()
    };
    let bound_layout_id = parsed
        .get("boundLayoutId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let desktop_id = parsed
        .get("desktopId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let desktop_name = parsed
        .get("desktopName")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();

    let (enabled, mut settings) = load_normalized_wm_state(coord.config_store());
    let mut updated_existing = false;
    let saved_workspace: Value;

    if let Some(items) = settings
        .pointer_mut("/workspaces/items")
        .and_then(Value::as_array_mut)
    {
        if !target_ws_id.is_empty()
            && let Some(existing) = items
                .iter_mut()
                .find(|it| it.get("id").and_then(Value::as_str) == Some(target_ws_id.as_str()))
            && let Some(obj) = existing.as_object_mut()
        {
            obj.insert("apps".to_string(), Value::Array(apps.clone()));
            if !bound_layout_id.is_empty() {
                obj.insert("boundLayoutId".to_string(), json!(bound_layout_id));
            }
            if !desktop_id.is_empty() {
                obj.insert("desktopId".to_string(), json!(desktop_id));
            }
            if !desktop_name.is_empty() {
                obj.insert("desktopName".to_string(), json!(desktop_name));
            }
            saved_workspace = Value::Object(obj.clone());
            updated_existing = true;
        } else {
            let next_num = items.len() + 1;
            let ws_name = format!("工作区 #{next_num}");
            let new_ws = json!({
                "id": ws_id,
                "name": ws_name,
                "boundLayoutId": bound_layout_id,
                "desktopId": desktop_id,
                "desktopName": desktop_name,
                "moveExistingWindows": true,
                "unrelatedAction": "keep",
                "createDesktopShortcut": false,
                "apps": apps,
            });
            items.push(new_ws.clone());
            saved_workspace = new_ws;
        }
    } else {
        saved_workspace = json!({
            "id": ws_id,
            "name": "工作区 #1",
            "boundLayoutId": bound_layout_id,
            "desktopId": desktop_id,
            "desktopName": desktop_name,
            "moveExistingWindows": true,
            "unrelatedAction": "keep",
            "createDesktopShortcut": false,
            "apps": apps,
        });
    }

    let _ = persist_normalized_wm_state(coord.config_store(), None, enabled, &settings);
    push_window_manager_config_to_overlay(coord);

    if restore_settings {
        restore_settings_window_after_overlay_session(coord);
    }

    if coord
        .registry()
        .resident_pid(ResidentRole::GpuiHost)
        .is_some()
    {
        let ev_payload = json!({
            "captured": true,
            "updatedExisting": updated_existing,
            "monitors": monitors,
            "workspace": saved_workspace,
        });
        let _ = coord.registry().send_resident_envelope(
            ResidentRole::GpuiHost,
            &HostEnvelope::event("settings", "windowManager:workspaceCaptured", ev_payload),
            OutboundPriority::ControlHigh,
        );
        push_state_changed_to_gpui(coord);
    }
    t3k_info!(
        "实时工作区捕获已原子落盘并同步至设置页 (updated_existing={}, apps={})",
        updated_existing,
        apps.len()
    );
}

/// 1:1 对齐 C++ `WindowKitController::handleLayoutEditorResult`：
/// 支持 `LayoutHub` 全量 `hubSync` 与 1:1 全屏编辑器单布局保存，落盘并同步热键与 GPUI。
fn handle_editor_result_event(coord: &Arc<P1RuntimeCoordinator>, payload: &Value) {
    let saved = payload.get("saved").and_then(Value::as_bool).unwrap_or(false);
    let restore_settings = payload
        .get("restoreSettings")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let result_path = payload
        .get("resultPath")
        .and_then(Value::as_str)
        .map(PathBuf::from);

    if !saved {
        if let Some(ref p) = result_path {
            let _ = std::fs::remove_file(p);
        }
        if restore_settings {
            restore_settings_window_after_overlay_session(coord);
        }
        return;
    }

    let result_opt = payload
        .get("result")
        .filter(|v| v.is_object())
        .cloned()
        .or_else(|| {
            result_path
                .as_ref()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        });
    if let Some(ref p) = result_path {
        let _ = std::fs::remove_file(p);
    }

    let Some(res) = result_opt else {
        if restore_settings {
            restore_settings_window_after_overlay_session(coord);
        }
        return;
    };

    let (enabled, mut settings) = load_normalized_wm_state(coord.config_store());
    let action_kind = res
        .get("action")
        .or_else(|| payload.get("action"))
        .and_then(Value::as_str)
        .unwrap_or("");

    if let Some(sz) = settings.get_mut("snapZones").and_then(Value::as_object_mut) {
        if action_kind == "hubSync" {
            if let Some(raw_lays) = res.get("layouts").and_then(Value::as_array) {
                let ui_lays: Vec<Value> = raw_lays
                    .iter()
                    .map(translate_rust_layout_to_ui)
                    .filter(|l| l.get("id").and_then(Value::as_str).is_some_and(|s| !s.is_empty()))
                    .collect();
                sz.insert("layouts".to_string(), Value::Array(ui_lays));
            }
            if let Some(raw_bindings) = res.get("monitorBindings") {
                let mut map = Map::new();
                if let Some(arr) = raw_bindings.as_array() {
                    for b in arr {
                        let mid = b.get("monitorId").and_then(Value::as_str).unwrap_or("").trim();
                        let did = b.get("desktopId").and_then(Value::as_str).unwrap_or("").trim();
                        let lid = b.get("layoutId").and_then(Value::as_str).unwrap_or("").trim();
                        if !mid.is_empty() && !lid.is_empty() {
                            let key = if did.is_empty() {
                                mid.to_string()
                            } else {
                                format!("{mid}@{did}")
                            };
                            map.insert(key, json!(lid));
                        }
                    }
                } else if let Some(obj) = raw_bindings.as_object() {
                    map = obj.clone();
                }
                sz.insert("monitorBindings".to_string(), Value::Object(map));
            }
            if let Some(aid) = res.get("activeLayoutId").and_then(Value::as_str)
                && !aid.is_empty()
            {
                sz.insert("activeLayoutId".to_string(), json!(aid));
            }
            if let Some(gap) = res.get("zoneGap").and_then(Value::as_i64) {
                sz.insert("zoneGap".to_string(), json!(gap.clamp(0, 64)));
            }
        } else if let Some(rust_lay) = res.get("layout").filter(|v| v.is_object()) {
            let ui_lay = translate_rust_layout_to_ui(rust_lay);
            if let Some(lid) = ui_lay.get("id").and_then(Value::as_str).map(String::from)
                && !lid.is_empty()
            {
                let lays = sz
                    .entry("layouts".to_string())
                    .or_insert_with(|| json!([]));
                if let Some(arr) = lays.as_array_mut() {
                    if let Some(pos) = arr
                        .iter()
                        .position(|it| it.get("id").and_then(Value::as_str) == Some(lid.as_str()))
                    {
                        arr[pos] = ui_lay;
                    } else {
                        arr.push(ui_lay);
                    }
                }
                sz.insert("activeLayoutId".to_string(), json!(lid.clone()));
                if let Some(gap) = res.get("zoneGap").and_then(Value::as_i64) {
                    sz.insert("zoneGap".to_string(), json!(gap.clamp(0, 64)));
                }
                let mid = res.get("monitorId").and_then(Value::as_str).unwrap_or("").trim();
                let did = res.get("desktopId").and_then(Value::as_str).unwrap_or("").trim();
                let per_vd = res
                    .get("perVirtualDesktop")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if !mid.is_empty() {
                    let bkey = if per_vd && !did.is_empty() {
                        format!("{mid}@{did}")
                    } else {
                        mid.to_string()
                    };
                    let bindings = sz
                        .entry("monitorBindings".to_string())
                        .or_insert_with(|| json!({}));
                    if let Some(bobj) = bindings.as_object_mut() {
                        bobj.insert(bkey, json!(lid));
                    }
                }
            }
        }
    }

    let _ = persist_normalized_wm_state(coord.config_store(), None, enabled, &settings);
    sync_window_manager_hotkeys(coord);
    push_window_manager_config_to_overlay(coord);

    if restore_settings {
        restore_settings_window_after_overlay_session(coord);
    }
    push_state_changed_to_gpui(coord);
    t3k_info!("分屏布局编辑结果已原子落盘并同步 (action='{}')", action_kind);
}

/// 1:1 对齐 C++ `WindowKitController::handleWorkspaceDialogJumpResult`：
/// 将工作区中枢选中的目录直接导航至当前打开/保存文件对话框。
fn handle_dialog_jump_event(coord: &P1RuntimeCoordinator, payload: &Value) {
    let hwnd = payload.get("hwnd").and_then(Value::as_i64).unwrap_or(0);
    let path = payload
        .get("path")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if hwnd == 0 || path.is_empty() {
        return;
    }
    let resp = coord.bridge().dispatch_sync(RpcRequest {
        method: "dialog.navigateToFolder".to_string(),
        trace_id: "wm-ws-dialog-jump".to_string(),
        payload: json!({ "hwnd": hwnd, "path": path }),
    });
    t3k_info!(
        "工作区中枢文件对话框目录直达: hwnd=0x{:x}, path='{}', ok={}",
        hwnd,
        path,
        resp.ok
    );
}

/// 持久化 Quick Switch 自由拖拽/缩放后的窗口尺寸与屏幕相对位置。
fn handle_quick_switch_bounds_event(coord: &P1RuntimeCoordinator, payload: &Value) {
    let (enabled, mut settings) = load_normalized_wm_state(coord.config_store());
    let Some(qs) = settings
        .get_mut("quickSwitch")
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    let mut changed = false;
    for key in [
        "customWidthDip",
        "customHeightDip",
        "listWidthRatio",
        "customMonitorId",
        "customRelRect",
    ] {
        if let Some(v) = payload.get(key) {
            qs.insert(key.to_string(), v.clone());
            changed = true;
        }
    }
    if changed {
        let _ = persist_normalized_wm_state(coord.config_store(), None, enabled, &settings);
        push_state_changed_to_gpui(coord);
    }
}

// ── 7. 多屏/虚拟桌面绑定审计与清理（统一 monitorId@desktopId + Fail-Closed 护栏）──

fn is_hardware_monitor_id(lower_id: &str) -> bool {
    lower_id.starts_with("display#") || lower_id.starts_with("edid_")
}

pub fn audit_window_manager_bindings(coord: &P1RuntimeCoordinator) -> Value {
    let monitors = enumerate_system_monitors();
    let mut live_monitors: BTreeSet<String> = BTreeSet::new();
    let mut has_hardware_mon_id = false;
    for m in &monitors {
        for field in ["id", "deviceName"] {
            if let Some(id) = m.get(field).and_then(Value::as_str)
                && !id.is_empty()
            {
                let low = id.to_ascii_lowercase();
                if is_hardware_monitor_id(&low) {
                    has_hardware_mon_id = true;
                }
                live_monitors.insert(low);
            }
        }
    }
    let vds = query_virtual_desktops();
    let live_desktops: BTreeSet<String> = vds
        .get("desktops")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|d| d.get("id").and_then(Value::as_str).map(|s| s.to_ascii_lowercase()))
                .collect()
        })
        .unwrap_or_default();

    let (_, settings) = load_normalized_wm_state(coord.config_store());
    let mut offline_monitors = Vec::new();
    let mut removed_desktops = Vec::new();
    let mut total_bindings = 0usize;

    if let Some(bindings) = settings
        .pointer("/snapZones/monitorBindings")
        .and_then(Value::as_object)
    {
        for (raw_key, val) in bindings {
            let Some(lid) = val.as_str() else { continue };
            total_bindings += 1;
            let (mon_id, desk_id) = match raw_key.rsplit_once('@') {
                Some((m, d)) if !m.is_empty() && !d.is_empty() => (m, d),
                _ => (raw_key.as_str(), ""),
            };
            let lower_mon = mon_id.to_ascii_lowercase();
            let hw_audit_unavailable = is_hardware_monitor_id(&lower_mon) && !has_hardware_mon_id;
            if !live_monitors.is_empty()
                && !hw_audit_unavailable
                && !live_monitors.contains(&lower_mon)
            {
                offline_monitors.push(json!({
                    "key": raw_key,
                    "monitorId": mon_id,
                    "desktopId": desk_id,
                    "layoutId": lid,
                }));
            }
            if !desk_id.is_empty()
                && !live_desktops.is_empty()
                && !live_desktops.contains(&desk_id.to_ascii_lowercase())
            {
                removed_desktops.push(json!({
                    "key": raw_key,
                    "monitorId": mon_id,
                    "desktopId": desk_id,
                    "layoutId": lid,
                }));
            }
        }
    }

    // 顺带审计热键冲突（保留现有接口字段兼容）
    let mut conflicts = Vec::new();
    if let Some(hk_mgr) = coord.hotkey_manager() {
        let mut owners: BTreeMap<String, String> = BTreeMap::new();
        for hk in hk_mgr.snapshot_all() {
            let disp = hk.def.to_display_string();
            if disp.is_empty() {
                continue;
            }
            let norm = disp.to_ascii_lowercase();
            if let Some(prev) = owners.get(&norm) {
                conflicts.push(json!({
                    "shortcut": disp,
                    "first": prev,
                    "second": hk.name,
                }));
            } else {
                owners.insert(norm, hk.name);
            }
        }
    }

    let offline_mon_ids: Vec<String> = offline_monitors
        .iter()
        .filter_map(|v| v.get("key").and_then(Value::as_str).map(String::from))
        .collect();
    let removed_desk_ids: Vec<String> = removed_desktops
        .iter()
        .filter_map(|v| v.get("key").and_then(Value::as_str).map(String::from))
        .collect();

    json!({
        "success": true,
        "totalBindings": total_bindings,
        "offlineMonitorCount": offline_monitors.len(),
        "removedDesktopCount": removed_desktops.len(),
        "offlineMonitorIds": offline_mon_ids,
        "removedDesktopIds": removed_desk_ids,
        "offlineMonitorBindings": offline_monitors,
        "removedDesktopBindings": removed_desktops,
        "conflicts": conflicts,
        "hotkeyConflicts": conflicts,
    })
}

pub fn clean_stale_window_manager_bindings(
    coord: &Arc<P1RuntimeCoordinator>,
    clean_offline_monitors: bool,
    clean_removed_desktops: bool,
) -> Value {
    let audit = audit_window_manager_bindings(coord);
    let mut keys_to_remove: BTreeSet<String> = BTreeSet::new();
    if clean_offline_monitors
        && let Some(arr) = audit
            .get("offlineMonitorBindings")
            .and_then(Value::as_array)
    {
        for item in arr {
            if let Some(k) = item.get("key").and_then(Value::as_str) {
                keys_to_remove.insert(k.to_string());
            }
        }
    }
    if clean_removed_desktops
        && let Some(arr) = audit
            .get("removedDesktopBindings")
            .and_then(Value::as_array)
    {
        for item in arr {
            if let Some(k) = item.get("key").and_then(Value::as_str) {
                keys_to_remove.insert(k.to_string());
            }
        }
    }

    let mut removed_count = 0usize;
    if !keys_to_remove.is_empty() {
        let (enabled, mut settings) = load_normalized_wm_state(coord.config_store());
        if let Some(bmap) = settings
            .pointer_mut("/snapZones/monitorBindings")
            .and_then(Value::as_object_mut)
        {
            for k in &keys_to_remove {
                if bmap.remove(k).is_some() {
                    removed_count += 1;
                }
            }
        }
        if removed_count > 0 {
            let _ = persist_normalized_wm_state(coord.config_store(), None, enabled, &settings);
            push_window_manager_config_to_overlay(coord);
            push_state_changed_to_gpui(coord);
        }
    }
    json!({
        "success": true,
        "removedCount": removed_count,
    })
}

/// PowerToys FancyZones 布局导入至单一事实源。
pub fn import_powertoys_layouts_into_state(
    coord: &Arc<P1RuntimeCoordinator>,
    converted: Vec<Value>,
) -> Result<usize, RpcError> {
    let count = converted.len();
    let (enabled, mut settings) = load_normalized_wm_state(coord.config_store());
    if let Some(existing) = settings
        .pointer_mut("/snapZones/layouts")
        .and_then(Value::as_array_mut)
    {
        for lay in converted {
            let new_id = lay.get("id").and_then(Value::as_str).unwrap_or("");
            if !new_id.is_empty() {
                existing.retain(|e| e.get("id").and_then(Value::as_str) != Some(new_id));
            }
            existing.push(lay);
        }
    }
    persist_normalized_wm_state(coord.config_store(), None, enabled, &settings)
        .map_err(|e| RpcError::new("CONFIG_SET_FAILED", e))?;
    sync_window_manager_hotkeys(coord);
    push_window_manager_config_to_overlay(coord);
    push_state_changed_to_gpui(coord);
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings_compat_rpc::tests::make_test_root;

    #[test]
    fn get_and_update_settings_use_single_source_of_truth_with_defaults_and_zone_gap_sync() {
        let root = make_test_root("wm_ssot_defaults");
        let coord = root.coordinator();
        let initial = build_get_settings_response(&coord);
        assert_eq!(initial["enabled"], json!(false));
        assert_eq!(
            initial["settings"]["snapZones"]["layouts"]
                .as_array()
                .unwrap()
                .len(),
            6
        );

        let updated = update_window_manager_settings(
            &coord,
            &root.compliance(),
            &root.domain_sync(),
            &json!({
                "enabled": true,
                "settings": {
                    "features": { "snapZones": true, "workspaces": true },
                    "snapZones": { "zoneGap": 24 }
                }
            }),
        )
        .expect("updateSettings must succeed");
        assert_eq!(updated["enabled"], json!(true));
        assert_eq!(updated["settings"]["features"]["snapZones"], json!(true));
        assert_eq!(updated["settings"]["features"]["workspaces"], json!(true));
        assert_eq!(updated["settings"]["snapZones"]["zoneGap"], json!(24));
        let priority_gap = updated["settings"]["snapZones"]["layouts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|l| l["id"] == "template_priority_grid")
            .and_then(|l| l["gap"].as_i64());
        assert_eq!(priority_gap, Some(24));
    }

    #[test]
    fn reverse_events_persist_workspace_capture_editor_result_and_qs_bounds() {
        let root = make_test_root("wm_reverse_events");
        let coord = root.coordinator();

        // 1. workspaceCaptured 新建工作区落盘
        handle_overlay_window_manager_event(
            &coord,
            "workspaceCaptured",
            &json!({
                "captured": true,
                "restoreSettings": false,
                "snapshot": {
                    "boundLayoutId": "template_grid",
                    "desktopId": "desk-1",
                    "desktopName": "桌面 1",
                    "monitors": [{ "id": "MON1", "name": "Primary", "width": 2560, "height": 1440, "isPrimary": true }],
                    "apps": [{
                        "entryKind": "app",
                        "appName": "VS Code",
                        "exePath": "C:\\VSCode\\Code.exe",
                        "processName": "Code.exe",
                        "projectPath": "C:\\repo\\Tools3000",
                        "rect": { "left": 100, "top": 80, "right": 1500, "bottom": 1000 },
                        "relRect": { "relX": 0.04, "relY": 0.05, "relW": 0.55, "relH": 0.65 },
                        "iconDataUrl": "data:image/png;base64,AA=="
                    }]
                }
            }),
            1000,
        );
        let (_, st1) = load_normalized_wm_state(coord.config_store());
        let ws_items = st1["workspaces"]["items"].as_array().unwrap();
        assert_eq!(ws_items.len(), 1);
        assert_eq!(ws_items[0]["boundLayoutId"], json!("template_grid"));
        assert_eq!(ws_items[0]["apps"][0]["appName"], json!("VS Code"));
        assert_eq!(ws_items[0]["apps"][0]["rect"]["w"], json!(1400));
        let created_ws_id = ws_items[0]["id"].as_str().unwrap().to_string();

        // 2. workspaceCaptured 携带 targetWorkspaceId 覆盖已有工作区而非重复新增
        handle_overlay_window_manager_event(
            &coord,
            "workspaceCaptured",
            &json!({
                "captured": true,
                "restoreSettings": false,
                "snapshot": {
                    "targetWorkspaceId": created_ws_id,
                    "apps": [{ "appName": "Windows Terminal", "processName": "WindowsTerminal.exe" }]
                }
            }),
            1100,
        );
        let (_, st2) = load_normalized_wm_state(coord.config_store());
        let ws_items2 = st2["workspaces"]["items"].as_array().unwrap();
        assert_eq!(ws_items2.len(), 1);
        assert_eq!(ws_items2[0]["apps"][0]["appName"], json!("Windows Terminal"));

        // 3. editorResult 单布局保存反向翻译并绑定显示器
        handle_overlay_window_manager_event(
            &coord,
            "editorResult",
            &json!({
                "saved": true,
                "restoreSettings": false,
                "result": {
                    "saved": true,
                    "monitorId": "MON_PRIMARY",
                    "desktopId": "desk-1",
                    "perVirtualDesktop": true,
                    "zoneGap": 12,
                    "layout": {
                        "id": "custom_canvas_editor",
                        "name": "Editor Canvas",
                        "type": "canvas",
                        "builtIn": false,
                        "hotkeyDigit": 5,
                        "zones": [{ "index": 0, "x": 0.1, "y": 0.1, "width": 0.4, "height": 0.8 }]
                    }
                }
            }),
            1200,
        );
        let (_, st3) = load_normalized_wm_state(coord.config_store());
        assert_eq!(st3["snapZones"]["activeLayoutId"], json!("custom_canvas_editor"));
        assert_eq!(
            st3["snapZones"]["monitorBindings"]["MON_PRIMARY@desk-1"],
            json!("custom_canvas_editor")
        );
        let saved_lay = st3["snapZones"]["layouts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|l| l["id"] == "custom_canvas_editor")
            .expect("custom canvas layout must be persisted");
        assert_eq!(saved_lay["zones"][0]["w"].as_f64().unwrap(), 40.0);

        // 4. quickSwitchBounds 持久化
        handle_overlay_window_manager_event(
            &coord,
            "quickSwitchBounds",
            &json!({
                "customWidthDip": 920.0,
                "customHeightDip": 560.0,
                "listWidthRatio": 0.38,
                "customMonitorId": "MON_PRIMARY"
            }),
            1300,
        );
        let (_, st4) = load_normalized_wm_state(coord.config_store());
        assert_eq!(st4["quickSwitch"]["customWidthDip"], json!(920.0));
        assert_eq!(st4["quickSwitch"]["listWidthRatio"], json!(0.38));
    }

    #[test]
    fn audit_and_clean_stale_bindings_handle_monitor_at_desktop_keys() {
        let root = make_test_root("wm_audit_clean");
        let coord = root.coordinator();
        let _ = update_window_manager_settings(
            &coord,
            &root.compliance(),
            &root.domain_sync(),
            &json!({
                "enabled": true,
                "settings": {
                    "snapZones": {
                        "monitorBindings": {
                            "OFFLINE_FAKE_MON@dead-desktop-guid": "template_grid"
                        }
                    }
                }
            }),
        )
        .unwrap();
        let audit = audit_window_manager_bindings(&coord);
        assert_eq!(audit["totalBindings"], json!(1));
        assert!(audit["offlineMonitorCount"].as_u64().unwrap() >= 1);

        let cleaned = clean_stale_window_manager_bindings(&coord, true, true);
        assert_eq!(cleaned["removedCount"], json!(1));
        let audit_after = audit_window_manager_bindings(&coord);
        assert_eq!(audit_after["totalBindings"], json!(0));
    }

    #[test]
    fn cross_module_searchable_workspaces_and_always_on_top_toast_contract() {
        let root = make_test_root("wm_cross_module");
        let coord = root.coordinator();
        let _ = update_window_manager_settings(
            &coord,
            &root.compliance(),
            &root.domain_sync(),
            &json!({
                "enabled": true,
                "settings": {
                    "features": { "workspaces": true },
                    "workspaces": {
                        "items": [{
                            "id": "ws-dev-1",
                            "name": "前端研发工作区",
                            "apps": [{ "appName": "VS Code" }, { "appName": "Chrome" }]
                        }]
                    }
                }
            }),
        )
        .unwrap();

        // 1. 全局搜索离线瞬搜命中工作区（支持中文拼音与 ws:// 协议）
        let hits_resp = root.bridge().dispatch_sync(RpcRequest {
            method: "search.queryLocalInstant".to_string(),
            trace_id: "t-ws-search".to_string(),
            payload: json!({ "query": "qdyf", "limit": 10 }),
        });
        assert!(hits_resp.ok, "queryLocalInstant must succeed: {:?}", hits_resp.error);
        let hits = hits_resp.data.expect("queryLocalInstant data");
        let arr = hits["results"].as_array().expect("results array");
        assert!(
            arr.iter()
                .any(|r| r["path"] == json!("ws://ws-dev-1") && r["commandCategory"] == json!("workspace")),
            "expected workspace ws://ws-dev-1 in local search results, got: {arr:?}"
        );

        // 2. search.openFile 识别 ws:// 协议
        let open_resp = root.bridge().dispatch_sync(RpcRequest {
            method: "search.openFile".to_string(),
            trace_id: "t-ws-open".to_string(),
            payload: json!({ "path": "ws://ws-dev-1", "dryRunForTest": true }),
        });
        assert!(open_resp.ok, "openFile ws:// must succeed: {:?}", open_resp.error);
        let open_res = open_resp.data.expect("openFile ws:// data");
        assert_eq!(open_res["kind"], json!("workspace"));
        assert_eq!(open_res["workspaceId"], json!("ws-dev-1"));

        // 3. alwaysOnTopResult 文案严格 0 Emoji 且区分中英文及提权失败
        assert_eq!(format_always_on_top_toast_text(1, "zh-CN"), Some("已置顶当前窗口"));
        assert_eq!(format_always_on_top_toast_text(2, "zh-CN"), Some("已取消窗口置顶"));
        assert_eq!(
            format_always_on_top_toast_text(3, "zh-CN"),
            Some("置顶失败：目标窗口需要管理员权限")
        );
        assert_eq!(format_always_on_top_toast_text(1, "en-US"), Some("Window pinned on top"));
        assert_eq!(format_always_on_top_toast_text(4, "zh-CN"), Some("已取消全部窗口置顶"));
        assert_eq!(format_always_on_top_toast_text(4, "en-US"), Some("Unpinned all windows"));
        assert_eq!(format_always_on_top_toast_text(99, "zh-CN"), None);

        // 4. alwaysOnTopResult 反向事件必须同步 P1 PinSessionSsot 账本 (pin / unpin / unpinAll)
        handle_always_on_top_result_event(&coord, &json!({ "code": 1, "hwnd": 0x605C2 }));
        assert_eq!(coord.ledger().snapshot().always_on_top_hwnds.len(), 1);
        assert_eq!(coord.ledger().snapshot().always_on_top_hwnds[0].hwnd, 0x605C2);
        handle_always_on_top_result_event(&coord, &json!({ "code": 2, "hwnd": 0x605C2 }));
        assert_eq!(coord.ledger().snapshot().always_on_top_hwnds.len(), 0);
        handle_always_on_top_result_event(&coord, &json!({ "code": 1, "hwnd": 0x605C2 }));
        handle_always_on_top_result_event(&coord, &json!({ "code": 1, "hwnd": 0x705C2 }));
        assert_eq!(coord.ledger().snapshot().always_on_top_hwnds.len(), 2);
        handle_always_on_top_result_event(&coord, &json!({ "code": 4, "hwnd": 0 }));
        assert_eq!(coord.ledger().snapshot().always_on_top_hwnds.len(), 0);
    }

    #[test]
    fn deep_merge_json_deletes_null_keys_and_clears_monitor_bindings_and_quick_switch() {
        let mut doc = json!({ "a": 1, "b": { "keep": true, "drop": 2 }, "arr": [1, 2] });
        deep_merge_json(
            &mut doc,
            &json!({ "a": null, "b": { "drop": null }, "arr": [3] }),
        );
        assert!(doc.get("a").is_none());
        assert!(doc["b"].get("drop").is_none());
        assert_eq!(doc["b"]["keep"], json!(true));
        assert_eq!(doc["arr"], json!([3]));

        let root = make_test_root("wm_rfc7396_reset");
        let coord = root.coordinator();
        let _ = update_window_manager_settings(
            &coord,
            &root.compliance(),
            &root.domain_sync(),
            &json!({
                "enabled": true,
                "settings": {
                    "snapZones": {
                        "monitorBindings": { "MON-1": "template_grid", "MON-2": "template_columns" }
                    },
                    "quickSwitch": {
                        "customWidthDip": 900.0,
                        "customMonitorId": "MON-1"
                    }
                }
            }),
        )
        .unwrap();

        let _ = update_window_manager_settings(
            &coord,
            &root.compliance(),
            &root.domain_sync(),
            &json!({
                "settings": {
                    "snapZones": { "monitorBindings": { "MON-2": null } },
                    "quickSwitch": { "resetCustomBounds": true }
                }
            }),
        )
        .unwrap();
        let (_, st) = load_normalized_wm_state(coord.config_store());
        assert_eq!(st["snapZones"]["monitorBindings"]["MON-1"], json!("template_grid"));
        assert!(st["snapZones"]["monitorBindings"].get("MON-2").is_none());
        assert!(st["quickSwitch"].get("customWidthDip").is_none());
        assert_eq!(st["quickSwitch"]["customMonitorId"], json!(""));
    }
}
