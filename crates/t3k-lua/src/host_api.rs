//! 依赖倒置 Lua 主机能力桥接契约 (`LuaHostBridge`) 与 URL 编解码原语。
//!
//! 通过 `LuaHostBridge` Trait 注入全部 11 组 `t3k.*` 主机 API：
//! `log`, `url`, `keyboard`, `mouse`, `clipboard`, `window`, `screen`, `ui`, `shell`, `fs`, `http`。
//! 抽象层保持 100% 纯净，零业务反向依赖，支持端到端 Mock Bridge 离线自动化测试。

use serde::{Deserialize, Serialize};
use t3k_system::{PathMediaClass, classify_path_media};

/// 判定 Lua 脚本路径介质类别（本地磁盘 / 网络路径 / WSL 等），复用于安全加载与日志追踪。
pub fn classify_script_path_media(path: &str) -> PathMediaClass {
    classify_path_media(path)
}

/// 屏幕像素 RGB 采样结果。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RgbColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

/// HTTP 请求结果。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpResponse {
    pub status: i32,
    pub body: String,
}

/// 窗口按进程名切换结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowToggleOutcome {
    Activated,
    Minimized,
    NotFound,
}

impl WindowToggleOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Activated => "activated",
            Self::Minimized => "minimized",
            Self::NotFound => "not_found",
        }
    }
}

/// 标准 RFC 3986 URL 百分号编码（保留 `[A-Za-z0-9\-_.~]`）。
pub fn url_encode(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len() * 3);
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0F) as usize] as char);
        }
    }
    out
}

/// 标准 URL 解码（支持 `%XX` 与 `+` 转空格）。
pub fn url_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

const fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// 依赖倒置的 11 组 `t3k.*` 宿主能力抽象接口。
///
/// 生产运行时可注入 Win32/业务宿主实现，单元测试可注入无副作用的 Mock 实现。
pub trait LuaHostBridge: Send + Sync {
    // 1. t3k.log
    fn log_info(&self, message: &str) {
        t3k_logging::t3k_info!("[Lua] {message}");
    }
    fn log_warn(&self, message: &str) {
        t3k_logging::t3k_warn!("[Lua] {message}");
    }
    fn log_error(&self, message: &str) {
        t3k_logging::t3k_error!("[Lua] {message}");
    }

    // 2. t3k.url（默认内置纯 Rust 实现）
    fn url_encode(&self, input: &str) -> String {
        url_encode(input)
    }
    fn url_decode(&self, input: &str) -> String {
        url_decode(input)
    }

    // 3. t3k.keyboard
    fn keyboard_send_keys(&self, _combo: &str) {}
    fn keyboard_key_down(&self, _vk: u32) {}
    fn keyboard_key_up(&self, _vk: u32) {}
    fn keyboard_type_text(&self, _text: &str) -> bool {
        false
    }

    // 4. t3k.mouse
    fn mouse_move_to(&self, _x: i32, _y: i32) {}
    fn mouse_click(&self, _button: i32) {}
    fn mouse_scroll(&self, _amount: i32) {}

    // 5. t3k.clipboard
    fn clipboard_get_text(&self) -> String {
        String::new()
    }
    fn clipboard_set_text(&self, _text: &str) -> bool {
        false
    }
    fn clipboard_capture_selected(&self) -> String {
        String::new()
    }

    // 6. t3k.window
    fn window_get_foreground(&self) -> i64 {
        0
    }
    fn window_get_title(&self, _hwnd: Option<i64>) -> String {
        String::new()
    }
    fn window_get_class(&self, _hwnd: Option<i64>) -> String {
        String::new()
    }
    fn window_get_process(&self, _hwnd: Option<i64>) -> String {
        String::new()
    }
    fn window_minimize(&self, _hwnd: Option<i64>) {}
    fn window_maximize(&self, _hwnd: Option<i64>) {}
    fn window_restore(&self, _hwnd: Option<i64>) {}
    fn window_close(&self, _hwnd: Option<i64>) {}
    fn window_set_topmost(&self, _topmost: bool, _hwnd: Option<i64>) {}
    fn window_activate_by_exe(&self, _exe_name: &str, _cmd_line_contains: Option<&str>) -> bool {
        false
    }
    fn window_toggle_by_exe(
        &self,
        _exe_name: &str,
        _cmd_line_contains: Option<&str>,
    ) -> WindowToggleOutcome {
        WindowToggleOutcome::NotFound
    }
    fn window_focus_by_title(&self, _title_substr: &str, _exe_name: Option<&str>) -> bool {
        false
    }

    // 7. t3k.screen
    fn screen_get_pixel_color(&self, _x: i32, _y: i32) -> RgbColor {
        RgbColor::default()
    }

    // 8. t3k.ui (+ 顶层别名 t3k.toast)
    fn ui_toast(&self, _message: &str) {}
    fn ui_notify(&self, _title: &str, _message: &str) {}
    fn ui_confirm(&self, _message: &str) -> bool {
        false
    }
    fn ui_input_box(&self, _prompt: &str) -> String {
        String::new()
    }

    // 9. t3k.shell
    fn shell_open(&self, _target: &str) {}
    fn shell_run(&self, _command: &str) -> bool {
        false
    }
    fn shell_run_async(&self, _command: &str) -> bool {
        false
    }

    // 10. t3k.fs
    fn fs_exists(&self, _path: &str) -> bool {
        false
    }
    fn fs_read_file(&self, _path: &str) -> String {
        String::new()
    }
    fn fs_write_file(&self, _path: &str, _content: &str) -> bool {
        false
    }

    // 11. t3k.http
    fn http_get(&self, _url: &str) -> HttpResponse {
        HttpResponse::default()
    }
    fn http_post(&self, _url: &str, _body: &str) -> HttpResponse {
        HttpResponse::default()
    }
}

/// 零副作用默认空实现（适合纯净沙箱与轻量嵌入）。
pub struct DefaultNoopHostBridge;

impl LuaHostBridge for DefaultNoopHostBridge {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_encode_and_decode_roundtrip_utf8() {
        let src = "hello world/中文?a=1&b=2";
        let enc = url_encode(src);
        assert_eq!(enc, "hello%20world%2F%E4%B8%AD%E6%96%87%3Fa%3D1%26b%3D2");
        assert_eq!(url_decode(&enc), src);
        assert_eq!(url_decode("a+b%20c"), "a b c");
    }
}
