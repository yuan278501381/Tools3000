//! 全双工统一信封 (`HostEnvelope`)、前台激活权移交策略与双管参数解析。
//!
//! 跨平台线协议结构与解析复用 `t3k_protocol::wire` (SSOT)，此处保留 Win32 前台激活权移交实现。

use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, GetForegroundWindow, GetWindowThreadProcessId,
};

pub use t3k_protocol::wire::{
    HostEnvelope, HostPipeArgs, parse_host_pipe_args, should_handoff_foreground_for_rpc,
};

/// 当且仅当前台焦点位于当前进程内且方法命中前台移交白名单时，调用 `AllowSetForegroundWindow(ASFW_ANY)`。
pub fn handoff_foreground_if_own_process_active(method: &str) -> bool {
    if !should_handoff_foreground_for_rpc(method) {
        return false;
    }
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return false;
        }
        let mut fg_pid: u32 = 0;
        GetWindowThreadProcessId(fg, Some(&mut fg_pid));
        if fg_pid == GetCurrentProcessId() {
            return AllowSetForegroundWindow(ASFW_ANY).is_ok();
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn foreground_handoff_policy_matches_dialog_and_window_rpcs() {
        assert!(should_handoff_foreground_for_rpc("tray.action"));
        assert!(should_handoff_foreground_for_rpc("windowManager.execAction"));
        assert!(should_handoff_foreground_for_rpc(
            "windowManager.previewBorderStyle"
        ));
        assert!(should_handoff_foreground_for_rpc("feedback.submit"));
        assert!(should_handoff_foreground_for_rpc("backup.browseDirectory"));
        assert!(should_handoff_foreground_for_rpc("config.export"));
        assert!(should_handoff_foreground_for_rpc("config.import"));
        assert!(should_handoff_foreground_for_rpc("capture.saveHistoryItemAs"));
        assert!(!should_handoff_foreground_for_rpc("general.getSettings"));
        assert!(!should_handoff_foreground_for_rpc("search.getIndexGeneration"));
        assert!(!should_handoff_foreground_for_rpc("invalid_without_dot"));
    }

    #[test]
    fn host_envelope_serde_and_pipe_args_parsing() {
        let env =
            HostEnvelope::rpc(7, "settings", "config.get", json!({ "key": "/general/theme" }));
        let raw = serde_json::to_string(&env).unwrap();
        assert!(!raw.contains("traceId"));
        let back: HostEnvelope = serde_json::from_str(&raw).unwrap();
        assert_eq!(back, env);

        // 向后兼容可选 traceId 字段
        let env_tr = HostEnvelope::rpc(8, "settings", "config.get", json!({}))
            .with_trace_id("tr-env-8");
        let raw_tr = serde_json::to_string(&env_tr).unwrap();
        assert!(raw_tr.contains("\"traceId\":\"tr-env-8\""));
        let back_tr: HostEnvelope = serde_json::from_str(&raw_tr).unwrap();
        assert_eq!(back_tr.trace_id.as_deref(), Some("tr-env-8"));

        let args = parse_host_pipe_args([
            "Tools3000_GpuiHost.exe",
            "--pipe",
            r"\\.\pipe\Tools3000RustDev_gpui_s1_u1234",
            "--parent-pid",
            "8888",
        ])
        .unwrap();
        assert_eq!(
            args.c2h_pipe,
            r"\\.\pipe\Tools3000RustDev_gpui_s1_u1234_c2h"
        );
        assert_eq!(
            args.h2c_pipe,
            r"\\.\pipe\Tools3000RustDev_gpui_s1_u1234_h2c"
        );
        assert_eq!(args.parent_pid, 8888);
    }
}
