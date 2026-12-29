// ─────────────────────────────────────────────────────────────────────────────
// window_manager/mod.rs — 原 WindowKit 5 窗 PAL 注入、零钩子状态协同与 --managed 宿主适配
//
// 职责边界：
//   1. 实现 t3k_window_manager::pal::{OverlayUiHost, OverlayGraphicsRenderer, AppsFolderIconDelegate}；
//   2. 消费 P1 CoherenceBlockReader 的 1ns 原子 host_context_bits，实现零低级钩子状态协同；
//   3. 支持 `--pipe` 模式运行期协调器激活与 `--managed` / `--dump-monitors` / `--capture-workspace`。
// ─────────────────────────────────────────────────────────────────────────────

pub mod graphics_renderer;
pub mod hook_policy;
pub mod runtime;
mod runtime_dispatch;

use crate::ipc_client::{CoherenceBlockReader, delegate_to_worker};
use crate::ui_native;
use crate::window_manager::graphics_renderer::NativeOverlayGraphicsRenderer;
use std::path::PathBuf;
use std::sync::Arc;
use t3k_window_manager::core::config::WindowKitConfig;
use t3k_window_manager::core::win_utils::{enumerate_monitors, monitors_to_json, write_text_file_atomic};
use t3k_window_manager::features::workspaces::capture_workspace_v2_json;
use t3k_window_manager::pal::{
    AppsFolderIconDelegate, LayoutHubViewState, OverlayUiHost, QuickSwitchViewState,
    WindowKitHostEventSink, WorkspaceCaptureViewState, WorkspaceHubViewState,
    WorkspaceProgressViewState, register_apps_folder_icon_delegate, register_host_event_sink,
    register_overlay_graphics_renderer, register_overlay_ui_host,
};

#[derive(Debug, Default)]
pub struct NativeOverlayUiHost;

impl OverlayUiHost for NativeOverlayUiHost {
    fn begin_quick_switch_session(&self) -> u64 {
        ui_native::begin_quick_switch_session()
    }

    fn invalidate_quick_switch_session(&self, expected_gen: u64) {
        ui_native::invalidate_quick_switch_session(expected_gen);
    }

    fn show_or_update_quick_switch(&self, state: QuickSwitchViewState) -> bool {
        ui_native::show_or_update_quick_switch(state)
    }

    fn focus_quick_switch_search(&self, expected_gen: u64) {
        ui_native::focus_quick_switch_search(expected_gen);
    }

    fn hide_quick_switch(&self, closing_gen: u64) {
        ui_native::hide_quick_switch(closing_gen);
    }

    fn hide_quick_switch_and_activate(&self, target_hwnd_raw: isize, closing_gen: u64) {
        ui_native::hide_quick_switch_and_activate(target_hwnd_raw, closing_gen);
    }

    fn show_or_update_layout_hub(&self, state: LayoutHubViewState) -> bool {
        ui_native::show_or_update_layout_hub(state)
    }

    fn hide_layout_hub(&self) {
        ui_native::hide_layout_hub();
    }

    fn raise_layout_hub_above_preview(&self) {
        ui_native::raise_layout_hub_above_preview();
    }

    fn show_or_update_workspace_capture(&self, state: WorkspaceCaptureViewState) -> bool {
        ui_native::show_or_update_workspace_capture(state)
    }

    fn hide_workspace_capture(&self) {
        ui_native::hide_workspace_capture();
    }

    fn show_or_update_workspace_progress(&self, state: WorkspaceProgressViewState) {
        ui_native::show_or_update_workspace_progress(state);
    }

    fn hide_workspace_progress(&self) {
        ui_native::hide_workspace_progress();
    }

    fn show_or_update_workspace_hub(&self, state: WorkspaceHubViewState) -> bool {
        ui_native::show_or_update_workspace_hub(state)
    }

    fn keep_workspace_hub_on_top(&self, reclaim_focus_if_cursor_inside: bool) {
        ui_native::keep_workspace_hub_on_top(reclaim_focus_if_cursor_inside);
    }

    fn hide_workspace_hub_and_restore(&self, restore_hwnd_raw: isize) {
        ui_native::hide_workspace_hub_and_restore(restore_hwnd_raw);
    }
}

/// Rule-H1 合规：AppsFolder 图标提取统一经 P1 -> P4 `Tools3000_Worker.exe` 隔离完成。
#[derive(Debug, Default)]
pub struct WorkerAppsFolderIconDelegate;

impl AppsFolderIconDelegate for WorkerAppsFolderIconDelegate {
    fn extract_apps_folder_rgba8(&self, aumid: &str, target_px: u32) -> Option<(u32, u32, Vec<u8>)> {
        let req = serde_json::json!({
            "aumid": aumid,
            "targetPx": target_px,
        });
        let resp = delegate_to_worker("extract-apps-folder-icon", &req).ok()?;
        let w = resp.get("width")?.as_u64()? as u32;
        let h = resp.get("height")?.as_u64()? as u32;
        let rgba_b64 = resp.get("rgbaBase64")?.as_str()?;
        let bytes = t3k_system::decode_base64(rgba_b64).ok()?;
        if bytes.len() == (w as usize) * (h as usize) * 4 {
            Some((w, h, bytes))
        } else {
            None
        }
    }
}

/// 将 WindowKit 5 窗反向事件经 P3 -> P1 命名管道回传至 P1 控制核（`editorResult`/`workspaceCaptured`/`dialogJump`/`openManager`）。
#[derive(Debug, Default)]
pub struct IpcWindowKitHostEventSink;

impl WindowKitHostEventSink for IpcWindowKitHostEventSink {
    fn emit_host_event(&self, event_name: &str, payload_json: &str) -> bool {
        if cfg!(test) {
            return true;
        }
        let payload = serde_json::from_str::<serde_json::Value>(payload_json)
            .unwrap_or_else(|_| serde_json::json!({ "raw": payload_json }));
        tools3000_ipc_client::emit_event("windowManager", event_name, payload)
    }
}

/// 将 P3 原生 D2D/DirectWrite 5 窗宿主与渲染器注入 `t3k-window-manager` PAL。
pub fn register_window_manager_pal() {
    register_overlay_ui_host(Arc::new(NativeOverlayUiHost));
    register_overlay_graphics_renderer(Arc::new(NativeOverlayGraphicsRenderer));
    register_apps_folder_icon_delegate(Arc::new(WorkerAppsFolderIconDelegate));
    register_host_event_sink(Arc::new(IpcWindowKitHostEventSink));
}

/// 在 `--pipe` 或 `--managed` 运行期激活 WindowKit 5 窗运行时协调器。
pub fn activate_window_manager_runtime(
    ns_prefix: &str,
    parent_pid: u32,
    config_path: Option<&str>,
) {
    runtime::activate_runtime_on_main_thread(ns_prefix, parent_pid, config_path);
}

/// 读取 P1 共享连贯块（1ns 原子读，zero LL hook），供 QuickSwitch / SnapZones 协同判断。
pub fn read_coherence_context_bits(reader: &CoherenceBlockReader) -> u32 {
    reader.host_context_bits()
}

/// 兼容 `--dump-monitors` / `--capture-workspace` 一次性命令与 `--managed` 模式入口。
pub fn handle_window_manager_cli(args: &[String]) -> Option<i32> {
    let mut managed = false;
    let mut config_path: Option<PathBuf> = None;
    let mut parent_pid: Option<u32> = None;
    let mut dump_monitors: Option<PathBuf> = None;
    let mut capture_workspace: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--managed" => managed = true,
            "--config" if i + 1 < args.len() => {
                i += 1;
                config_path = Some(PathBuf::from(&args[i]));
            }
            "--parent-pid" if i + 1 < args.len() => {
                i += 1;
                parent_pid = args[i].parse::<u32>().ok();
            }
            "--dump-monitors" if i + 1 < args.len() => {
                i += 1;
                dump_monitors = Some(PathBuf::from(&args[i]));
            }
            "--capture-workspace" if i + 1 < args.len() => {
                i += 1;
                capture_workspace = Some(PathBuf::from(&args[i]));
            }
            _ => {}
        }
        i += 1;
    }

    if let Some(out) = dump_monitors {
        let monitors = enumerate_monitors();
        let json = monitors_to_json(&monitors);
        return Some(if write_text_file_atomic(&out, &json.to_string_pretty()).is_ok() {
            0
        } else {
            1
        });
    }

    if let Some(out) = capture_workspace {
        let cfg = hook_policy::load_config_for_one_shot_capture(config_path.as_deref(), &out);
        let json = capture_workspace_v2_json(&cfg, None);
        return Some(if write_text_file_atomic(&out, &json.to_string_pretty()).is_ok() {
            0
        } else {
            1
        });
    }

    if managed {
        register_window_manager_pal();
        let cfg = config_path
            .as_deref()
            .and_then(|p| WindowKitConfig::load_from_file(p).ok())
            .unwrap_or_default();
        if !cfg.should_stay_resident() {
            return Some(0);
        }
        activate_window_manager_runtime(
            "Tools3000",
            parent_pid.unwrap_or(0),
            config_path.as_ref().and_then(|p| p.to_str()),
        );
        return None;
    }

    None
}
