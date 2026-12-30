//! 全双工统一信封 (`HostEnvelope`)、前台激活权移交策略与双管参数解析。
//!
//! 与 `src/ui_shared/ipc_client/src/envelope.rs` 及 `pipe_transport.rs` 100% 协议兼容。

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, GetForegroundWindow, GetWindowThreadProcessId,
};

/// 全双工统一信封（与 GPUI/Slint 宿主客户端 1:1 字段对齐，向后兼容追加可选 `traceId`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostEnvelope {
    /// 消息类型：`"hello"` | `"ping"` | `"pong"` | `"cmd"` | `"rpc"` | `"rpc_resp"` | `"event"` | `"shutdown"`
    pub kind: String,
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub target: String,
    #[serde(default)]
    pub method: String,
    #[serde(default)]
    pub payload: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace_id: Option<String>,
}

impl HostEnvelope {
    pub fn hello(payload: Value) -> Self {
        Self {
            kind: "hello".to_string(),
            id: 0,
            target: "host".to_string(),
            method: "ready".to_string(),
            payload,
            trace_id: None,
        }
    }

    pub fn ping(id: u64) -> Self {
        Self {
            kind: "ping".to_string(),
            id,
            target: "host".to_string(),
            method: "ping".to_string(),
            payload: json!({}),
            trace_id: None,
        }
    }

    pub fn pong(id: u64) -> Self {
        Self {
            kind: "pong".to_string(),
            id,
            target: "host".to_string(),
            method: "pong".to_string(),
            payload: json!({ "ok": true }),
            trace_id: None,
        }
    }

    pub fn rpc(id: u64, target: impl Into<String>, method: impl Into<String>, payload: Value) -> Self {
        Self {
            kind: "rpc".to_string(),
            id,
            target: target.into(),
            method: method.into(),
            payload,
            trace_id: None,
        }
    }

    pub fn rpc_resp(
        id: u64,
        target: impl Into<String>,
        method: impl Into<String>,
        payload: Value,
    ) -> Self {
        Self {
            kind: "rpc_resp".to_string(),
            id,
            target: target.into(),
            method: method.into(),
            payload,
            trace_id: None,
        }
    }

    pub fn cmd(target: impl Into<String>, method: impl Into<String>, payload: Value) -> Self {
        Self {
            kind: "cmd".to_string(),
            id: 0,
            target: target.into(),
            method: method.into(),
            payload,
            trace_id: None,
        }
    }

    pub fn event(target: impl Into<String>, method: impl Into<String>, payload: Value) -> Self {
        Self {
            kind: "event".to_string(),
            id: 0,
            target: target.into(),
            method: method.into(),
            payload,
            trace_id: None,
        }
    }

    pub fn shutdown() -> Self {
        Self {
            kind: "shutdown".to_string(),
            id: 0,
            target: "*".to_string(),
            method: "shutdown".to_string(),
            payload: json!({}),
            trace_id: None,
        }
    }

    pub fn with_trace_id(mut self, trace_id: impl Into<String>) -> Self {
        let tid = trace_id.into();
        if !tid.trim().is_empty() {
            self.trace_id = Some(tid);
        }
        self
    }
}

/// 判断该 RPC 是否可能由宿主或其短命子进程弹出系统文件对话框或独立原生窗口，
/// 需要在发送前将当前活跃 UI 进程的 Windows 前台激活权合法移交给宿主进程链。
pub fn should_handoff_foreground_for_rpc(method: &str) -> bool {
    if matches!(
        method,
        "tray.action"
            | "windowManager.execAction"
            | "windowManager.previewBorderStyle"
            | "feedback.submit"
    ) {
        return true;
    }
    let Some((_, action)) = method.split_once('.') else {
        return false;
    };
    const PREFIXES: &[&str] = &[
        "browse",
        "pick",
        "export",
        "import",
        "open",
        "show",
        "start",
        "launch",
        "capture",
        "execute",
        "run",
        "saveHistoryItemAs",
        "print",
        "restart",
    ];
    PREFIXES.iter().any(|p| action.starts_with(p))
}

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

/// 宿主双单向命名管道命令行参数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostPipeArgs {
    pub c2h_pipe: String,
    pub h2c_pipe: String,
    pub parent_pid: u32,
}

/// 解析 `--pipe <prefix> --parent-pid <pid>` 或显式 `--c2h <pipe> --h2c <pipe> --parent-pid <pid>`。
pub fn parse_host_pipe_args<I, S>(args: I) -> Option<HostPipeArgs>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let list: Vec<String> = args.into_iter().map(|s| s.as_ref().to_string()).collect();
    let mut pipe_prefix = String::new();
    let mut c2h = String::new();
    let mut h2c = String::new();
    let mut parent_pid = 0u32;

    let mut i = 0;
    while i < list.len() {
        match list[i].as_str() {
            "--pipe" if i + 1 < list.len() => {
                pipe_prefix = list[i + 1].clone();
                i += 2;
            }
            "--c2h" if i + 1 < list.len() => {
                c2h = list[i + 1].clone();
                i += 2;
            }
            "--h2c" if i + 1 < list.len() => {
                h2c = list[i + 1].clone();
                i += 2;
            }
            "--parent-pid" if i + 1 < list.len() => {
                parent_pid = list[i + 1].parse::<u32>().unwrap_or(0);
                i += 2;
            }
            _ => i += 1,
        }
    }

    if !pipe_prefix.is_empty() {
        if c2h.is_empty() {
            c2h = format!("{pipe_prefix}_c2h");
        }
        if h2c.is_empty() {
            h2c = format!("{pipe_prefix}_h2c");
        }
    }
    if c2h.is_empty() || h2c.is_empty() {
        return None;
    }
    Some(HostPipeArgs {
        c2h_pipe: c2h,
        h2c_pipe: h2c,
        parent_pid,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn foreground_handoff_policy_matches_dialog_and_window_rpcs() {
        assert!(should_handoff_foreground_for_rpc("tray.action"));
        assert!(should_handoff_foreground_for_rpc("windowManager.execAction"));
        assert!(should_handoff_foreground_for_rpc("windowManager.previewBorderStyle"));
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
        let env = HostEnvelope::rpc(7, "settings", "config.get", json!({ "key": "/general/theme" }));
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
        assert_eq!(args.c2h_pipe, r"\\.\pipe\Tools3000RustDev_gpui_s1_u1234_c2h");
        assert_eq!(args.h2c_pipe, r"\\.\pipe\Tools3000RustDev_gpui_s1_u1234_h2c");
        assert_eq!(args.parent_pid, 8888);
    }
}
