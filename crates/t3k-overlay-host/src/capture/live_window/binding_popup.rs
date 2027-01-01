//! 截图现场原生就地快捷键编辑浮窗 (`binding_popup.rs`) — 1:1 复刻 `main:CaptureBindingPopup.cpp` + `CaptureBindings.cpp`。
//!
//! 核心产品体验契约：
//! 1. 在截屏现场点击自定义工具栏底部「编辑快捷键」或录屏悬浮条「快捷键」按钮时，**绝不退出当前截屏/录屏**；
//! 2. 原地锚定弹出独立无边框微晶玻璃原生窗口 (`Tools3000.Capture.ShortcutEditor`)，硬件圆角 `14*s` + 避让截图录制；
//! 3. 完整支持 4 场景 Tab（截图标注 / 多区拼图 / 长截图 / 录屏）、47 条命令、双列分页（滚轮/按钮翻页）、
//!    点击原地录制键盘组合键或鼠标中键/侧键、`Backspace` 解绑、冲突与保留键实时校验、一键「恢复此项」与「重置本类」；
//! 4. 进入录制态立即通知 P1 `hotkey.setPaused(true)` 防全局热键误触，退出录制或关闭浮窗自动恢复；
//! 5. 修改立即原子落盘至沙箱 `config.json`、即时同步回当前活跃截屏会话与工具栏键帽显示、并广播 IPC 事件至 P1；
//! 6. 按 `Esc` 若在录制态仅取消录制，否则仅关闭快捷键浮窗并平滑把焦点交还给当前截屏现场！

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Mutex, OnceLock};

use serde_json::{Value, json};
use t3k_config::ConfigStore;
use t3k_graphics::corner_radius::apply_universal_rounded_corners;
use t3k_graphics::{
    ButtonPillState, ColorF, FloatingOverlayStyle, GlassPanelStyle, PointF, RectF, RectI,
    ThemePalette, VectorIconId, draw_button_pill, draw_glass_panel,
};
use t3k_system::RuntimeCapabilitiesHub;
use t3k_system::fs_atomic::atomic_write_bytes;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT};
use windows::Win32::Graphics::Direct2D::{
    D2D1_FEATURE_LEVEL_DEFAULT, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
    D2D1_RENDER_TARGET_USAGE_NONE, ID2D1RenderTarget,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, BitBlt, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, EndPaint, GdiFlush, GetMonitorInfoW, HDC, HGDIOBJ,
    InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect, PAINTSTRUCT, SRCCOPY,
    SelectObject,
};
use windows::Win32::UI::Input::Ime::{HIMC, ImmAssociateContextEx};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, GetKeyState, ReleaseCapture, SetCapture, SetFocus, VK_BACK, VK_CONTROL, VK_DELETE,
    VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_F2, VK_F4, VK_F24, VK_HOME, VK_INSERT, VK_LEFT,
    VK_LWIN, VK_MENU, VK_NEXT, VK_OEM_1, VK_OEM_2, VK_OEM_3, VK_OEM_4, VK_OEM_5, VK_OEM_6,
    VK_OEM_7, VK_OEM_COMMA, VK_OEM_MINUS, VK_OEM_PERIOD, VK_OEM_PLUS, VK_PRIOR, VK_RETURN,
    VK_RIGHT, VK_RWIN, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetClientRect,
    GetForegroundWindow, GetWindowLongPtrW, IDC_ARROW, IDC_HAND, IsWindow, IsWindowVisible,
    LoadCursorW, PostMessageW, RegisterClassW, SW_SHOW, SWP_NOACTIVATE, SWP_NOZORDER, SetCursor,
    SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow, WA_INACTIVE, WM_ACTIVATE,
    WM_CLOSE, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_NCDESTROY, WM_PAINT, WM_SETFOCUS, WM_SHOWWINDOW, WM_SYSKEYDOWN,
    WM_XBUTTONDOWN, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{Interface, PCWSTR};

use crate::capture::capture_overlay::CaptureOverlayMultiMonitor;
use crate::capture::live_window::popover_widgets::{
    draw_popover_divider_themed_d2d, draw_segmented_active_card_themed_d2d,
    draw_segmented_track_themed_d2d,
};
use crate::capture::live_window::prefs_io::{
    ShortcutBindingSpec, load_capture_config_root, resolve_sandbox_config_path,
};
use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    TextDrawOptions, color_to_d2d, compute_effective_ui_scale_for_point,
    draw_themed_text_with_options_d2d, rect_f_to_d2d, render_vector_icon_d2d, to_wide_null,
    with_overlay_gfx,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{TextAlign, TextParaAlign, TextWeight, rounded_rect};
use crate::theme_sync::{OverlayThemeHub, to_graphics_material};

/// 快捷键编辑浮窗 Win32 窗口类名（1:1 对齐 `main:CaptureBindingPopup.cpp`）。
pub const CLASS_CAPTURE_BINDING_POPUP: &str = "Tools3000.Capture.ShortcutEditor";
/// 延迟异步打开浮窗的宿主自定义消息（规避持有全局状态锁期间同步 `ShowWindow` 引发 `WM_ACTIVATE` 死锁）。
pub const WM_APP_OPEN_BINDING_POPUP: u32 = 0x8000 + 91;

/// 4 大场景分类（1:1 对齐 `main:CaptureBindings.h::Scope`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum BindingScope {
    Shot = 0,
    Collage = 1,
    Scroll = 2,
    Record = 3,
}

impl BindingScope {
    pub const ALL: [Self; 4] = [Self::Shot, Self::Collage, Self::Scroll, Self::Record];

    pub const fn from_index(idx: usize) -> Option<Self> {
        match idx {
            0 => Some(Self::Shot),
            1 => Some(Self::Collage),
            2 => Some(Self::Scroll),
            3 => Some(Self::Record),
            _ => None,
        }
    }

    pub const fn tab_label(self, zh: bool) -> &'static str {
        match (self, zh) {
            (Self::Shot, true) => "截图标注",
            (Self::Shot, false) => "Capture",
            (Self::Collage, true) => "多区拼图",
            (Self::Collage, false) => "Collage",
            (Self::Scroll, true) => "长截图",
            (Self::Scroll, false) => "Scroll",
            (Self::Record, true) => "录屏",
            (Self::Record, false) => "Record",
        }
    }
}

/// 单条可绑定快捷键命令元数据（1:1 对齐 `main:CaptureBindings.cpp:11-57` 全部 47 项）。
#[derive(Debug, Clone, Copy)]
pub struct BindingCommand {
    pub scope: BindingScope,
    pub id: &'static str,
    pub title_zh: &'static str,
    pub title_en: &'static str,
    pub default_key: &'static str,
    pub config_path: &'static str,
    pub legacy_path: Option<&'static str>,
    pub alias: &'static str,
}

impl BindingCommand {
    #[inline]
    pub const fn title(&self, zh: bool) -> &'static str {
        if zh { self.title_zh } else { self.title_en }
    }
}

const fn cmd(
    scope: BindingScope,
    id: &'static str,
    title_zh: &'static str,
    title_en: &'static str,
    default_key: &'static str,
    config_path: &'static str,
    legacy_path: Option<&'static str>,
    alias: &'static str,
) -> BindingCommand {
    BindingCommand {
        scope,
        id,
        title_zh,
        title_en,
        default_key,
        config_path,
        legacy_path,
        alias,
    }
}

/// 47 条全量截图/拼图/长截图/录屏快捷键命令真相源。
pub const BINDING_COMMANDS: &[BindingCommand] = &[
    // 1. 截图标注 (29)
    cmd(BindingScope::Shot, "rect", "矩形", "Rectangle", "R", "/capture/keys/rect", None, ""),
    cmd(BindingScope::Shot, "ellipse", "椭圆", "Ellipse", "O", "/capture/keys/ellipse", None, ""),
    cmd(BindingScope::Shot, "line", "直线", "Line", "L", "/capture/keys/line", None, ""),
    cmd(BindingScope::Shot, "arrow", "箭头", "Arrow", "Q", "/capture/keys/arrow", None, "Alt+A"),
    cmd(BindingScope::Shot, "pen", "画笔", "Pen", "P", "/capture/keys/pen", None, ""),
    cmd(BindingScope::Shot, "highlight", "荧光笔", "Highlighter", "H", "/capture/keys/highlight", None, ""),
    cmd(BindingScope::Shot, "text", "文字", "Text", "T", "/capture/keys/text", None, ""),
    cmd(BindingScope::Shot, "number", "序号", "Number", "N", "/capture/keys/number", None, ""),
    cmd(BindingScope::Shot, "magnifier", "放大镜", "Magnifier", "Z", "/capture/keys/magnifier", None, "G"),
    cmd(BindingScope::Shot, "spotlight", "聚光灯", "Spotlight", "Shift+0", "/capture/keys/spotlight", None, ""),
    cmd(BindingScope::Shot, "mosaic", "马赛克", "Mosaic", "M", "/capture/keys/mosaic", None, ""),
    cmd(BindingScope::Shot, "inpaint", "智能消除", "Inpaint", "E", "/capture/keys/inpaint", None, "I"),
    cmd(BindingScope::Shot, "eraser", "橡皮擦", "Eraser", "", "/capture/keys/eraser", None, ""),
    cmd(BindingScope::Shot, "undo", "撤销", "Undo", "Ctrl+Z", "/capture/keys/undo", None, ""),
    cmd(BindingScope::Shot, "redo", "重做", "Redo", "Ctrl+Y", "/capture/keys/redo", None, "Ctrl+Shift+Z"),
    cmd(BindingScope::Shot, "ocr", "提取文字", "Extract text", "Ctrl+O", "/capture/shortcutOcr", Some("/capture/keys/ocr"), "Ctrl+Shift+O"),
    cmd(BindingScope::Shot, "translate", "原位翻译", "Translate", "Ctrl+T", "/capture/shortcutTranslate", Some("/capture/keys/translate"), ""),
    cmd(BindingScope::Shot, "qrcode", "二维码", "QR code", "Ctrl+Q", "/capture/shortcutQrCode", Some("/capture/keys/qrCode"), ""),
    cmd(BindingScope::Shot, "pin", "贴图置顶", "Pin", "F3", "/capture/shortcutPin", Some("/capture/keys/pin"), ""),
    cmd(BindingScope::Shot, "collage", "多区域拼图", "Collage", "", "/capture/keys/collage", None, ""),
    cmd(BindingScope::Shot, "scroll", "长截图", "Scrolling Capture", "F4", "/capture/shortcutScrollCapture", Some("/capture/keys/scrollCapture"), ""),
    cmd(BindingScope::Shot, "record", "区域录屏", "Record region", "", "/capture/keys/record", None, ""),
    cmd(BindingScope::Shot, "beauty", "美化外壳", "Frame", "B", "/capture/keys/beauty", None, ""),
    cmd(BindingScope::Shot, "watermark", "截图水印", "Watermark", "", "/capture/keys/watermark", None, ""),
    cmd(BindingScope::Shot, "aspect_ratio", "选区比例", "Aspect Ratio", "", "/capture/keys/aspectRatio", None, ""),
    cmd(BindingScope::Shot, "copy", "复制", "Copy", "Ctrl+C", "/capture/keys/copy", None, ""),
    cmd(BindingScope::Shot, "save", "另存为", "Save as", "Ctrl+S", "/capture/keys/save", None, ""),
    cmd(BindingScope::Shot, "quick", "快速保存", "Quick save", "Ctrl+Shift+S", "/capture/keys/quick", None, ""),
    cmd(BindingScope::Shot, "confirm", "完成", "Done", "Enter", "/capture/keys/confirm", None, ""),
    // 2. 多区拼图 (6)
    cmd(BindingScope::Collage, "join.axis", "切换拼接方向", "Change direction", "Tab", "/capture/keys/joinAxis", None, ""),
    cmd(BindingScope::Collage, "join.undo", "撤销上一区域", "Undo region", "Ctrl+Z", "/capture/keys/joinUndo", None, "Backspace"),
    cmd(BindingScope::Collage, "join.save", "另存为", "Save as", "Ctrl+S", "/capture/keys/joinSave", None, ""),
    cmd(BindingScope::Collage, "join.quick", "快速保存", "Quick save", "Ctrl+Shift+S", "/capture/keys/joinQuick", None, ""),
    cmd(BindingScope::Collage, "join.done", "完成", "Done", "Enter", "/capture/keys/joinDone", None, ""),
    cmd(BindingScope::Collage, "join.copy", "复制", "Copy", "Ctrl+C", "/capture/keys/joinCopy", None, ""),
    // 3. 长截图 (6)
    cmd(BindingScope::Scroll, "long.pause", "暂停自动滚动", "Pause scrolling", "Space", "/capture/keys/longPause", None, ""),
    cmd(BindingScope::Scroll, "long.undo", "撤销上一段", "Undo segment", "Ctrl+Z", "/capture/keys/longUndo", None, ""),
    cmd(BindingScope::Scroll, "long.pin", "贴图置顶", "Pin", "F3", "/capture/keys/longPin", Some("/capture/shortcutPin"), ""),
    cmd(BindingScope::Scroll, "long.save", "另存为", "Save as", "Ctrl+S", "/capture/keys/longSave", None, ""),
    cmd(BindingScope::Scroll, "long.copy", "复制", "Copy", "Ctrl+C", "/capture/keys/longCopy", None, ""),
    cmd(BindingScope::Scroll, "long.done", "完成", "Done", "Enter", "/capture/keys/longDone", None, ""),
    // 4. 录屏 (6)
    cmd(BindingScope::Record, "Record", "录制 / 停止", "Record / stop", "Alt+Shift+R", "/hotkeys/Record", None, ""),
    cmd(BindingScope::Record, "Quick Fullscreen Record", "全屏录制", "Fullscreen", "", "/hotkeys/Quick Fullscreen Record", None, ""),
    cmd(BindingScope::Record, "Record Pause", "暂停 / 继续", "Pause / resume", "Ctrl+Shift+P", "/hotkeys/Record Pause", None, ""),
    cmd(BindingScope::Record, "Record Snapshot", "录制时截图", "Snapshot", "Ctrl+Shift+S", "/hotkeys/Record Snapshot", None, ""),
    cmd(BindingScope::Record, "Mute System Audio", "系统声音", "System audio", "Ctrl+Alt+Shift+S", "/hotkeys/Mute System Audio", None, ""),
    cmd(BindingScope::Record, "Mute Microphone", "麦克风", "Microphone", "Ctrl+Alt+Shift+M", "/hotkeys/Mute Microphone", None, ""),
];

/// 解析后的单条快捷键绑定（支持键盘组合键与鼠标中键/侧键）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedBinding {
    pub canonical: String,
    pub vk: u16,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub win: bool,
    pub mouse_button: Option<&'static str>,
}

impl ParsedBinding {
    #[inline]
    pub fn is_bound(&self) -> bool {
        !self.canonical.is_empty()
    }

    #[inline]
    pub fn is_mouse_button(&self) -> bool {
        self.mouse_button.is_some()
    }

    /// 规范解析按键字符串（支持 `"Ctrl+Shift+O"` / `"F3"` / `"MouseMiddle"` / `"MouseX1"` / `"MouseX2"` / `""`）。
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Some(Self::default());
        }
        let lower = trimmed.to_ascii_lowercase();
        let mouse_canon = match lower.as_str() {
            "mousemiddle" | "middle" | "mbutton" => Some("MouseMiddle"),
            "mousex1" | "xbutton1" | "x1" => Some("MouseX1"),
            "mousex2" | "xbutton2" | "x2" => Some("MouseX2"),
            _ => None,
        };
        if let Some(mc) = mouse_canon {
            return Some(Self {
                canonical: mc.to_string(),
                mouse_button: Some(mc),
                ..Default::default()
            });
        }
        let mut ctrl = false;
        let mut shift = false;
        let mut alt = false;
        let mut win = false;
        let mut key_vk = 0u16;
        let mut key_token: Option<String> = None;

        for part in trimmed.split('+').map(str::trim).filter(|s| !s.is_empty()) {
            let up = part.to_ascii_uppercase();
            match up.as_str() {
                "CTRL" | "CONTROL" => ctrl = true,
                "SHIFT" => shift = true,
                "ALT" => alt = true,
                "WIN" | "SUPER" | "META" => win = true,
                _ => {
                    let (vk, name) = parse_key_token(&up)?;
                    key_vk = vk;
                    key_token = Some(name);
                }
            }
        }
        let token = key_token?;
        let canonical = format_canonical(ctrl, shift, alt, win, &token);
        Some(Self {
            canonical,
            vk: key_vk,
            ctrl,
            shift,
            alt,
            win,
            mouse_button: None,
        })
    }

    /// 由实时按下虚拟键与修饰键构造绑定对象。
    pub fn from_vk(vk: u16, ctrl: bool, shift: bool, alt: bool, win: bool) -> Option<Self> {
        let name = vk_to_canonical_name(vk)?;
        let canonical = format_canonical(ctrl, shift, alt, win, &name);
        Some(Self {
            canonical,
            vk,
            ctrl,
            shift,
            alt,
            win,
            mouse_button: None,
        })
    }

    /// 格式化为用户可读键帽文案。
    pub fn display_label(&self, zh: bool) -> String {
        if let Some(mb) = self.mouse_button {
            return match (mb, zh) {
                ("MouseMiddle", true) => "鼠标中键".to_string(),
                ("MouseMiddle", false) => "Middle Click".to_string(),
                ("MouseX1", true) => "鼠标侧键 1".to_string(),
                ("MouseX1", false) => "Mouse X1".to_string(),
                ("MouseX2", true) => "鼠标侧键 2".to_string(),
                ("MouseX2", false) => "Mouse X2".to_string(),
                _ => mb.to_string(),
            };
        }
        if self.canonical.is_empty() {
            "—".to_string()
        } else {
            self.canonical.clone()
        }
    }
}

fn format_canonical(ctrl: bool, shift: bool, alt: bool, win: bool, key: &str) -> String {
    let mut parts: Vec<&str> = Vec::with_capacity(5);
    if ctrl {
        parts.push("Ctrl");
    }
    if alt {
        parts.push("Alt");
    }
    if shift {
        parts.push("Shift");
    }
    if win {
        parts.push("Win");
    }
    parts.push(key);
    parts.join("+")
}

fn parse_key_token(up: &str) -> Option<(u16, String)> {
    if up.len() == 1 {
        let b = up.as_bytes()[0];
        if b.is_ascii_uppercase() || b.is_ascii_digit() {
            return Some((b as u16, up.to_string()));
        }
        return match b {
            b'-' => Some((VK_OEM_MINUS.0, "-".to_string())),
            b'=' | b'+' => Some((VK_OEM_PLUS.0, "=".to_string())),
            b'[' => Some((VK_OEM_4.0, "[".to_string())),
            b']' => Some((VK_OEM_6.0, "]".to_string())),
            b',' => Some((VK_OEM_COMMA.0, ",".to_string())),
            b'.' => Some((VK_OEM_PERIOD.0, ".".to_string())),
            b'/' => Some((VK_OEM_2.0, "/".to_string())),
            b';' => Some((VK_OEM_1.0, ";".to_string())),
            b'\'' => Some((VK_OEM_7.0, "'".to_string())),
            b'\\' => Some((VK_OEM_5.0, "\\".to_string())),
            b'`' => Some((VK_OEM_3.0, "`".to_string())),
            _ => None,
        };
    }
    if let Some(num_str) = up.strip_prefix('F')
        && let Ok(n) = num_str.parse::<u16>()
        && (1..=24).contains(&n)
    {
        return Some((VK_F1.0 + (n - 1), format!("F{n}")));
    }
    match up {
        "ENTER" | "RETURN" => Some((VK_RETURN.0, "Enter".to_string())),
        "SPACE" => Some((VK_SPACE.0, "Space".to_string())),
        "TAB" => Some((VK_TAB.0, "Tab".to_string())),
        "ESC" | "ESCAPE" => Some((VK_ESCAPE.0, "Esc".to_string())),
        "BACKSPACE" | "BACK" => Some((VK_BACK.0, "Backspace".to_string())),
        "DELETE" | "DEL" => Some((VK_DELETE.0, "Delete".to_string())),
        "INSERT" | "INS" => Some((VK_INSERT.0, "Insert".to_string())),
        "HOME" => Some((VK_HOME.0, "Home".to_string())),
        "END" => Some((VK_END.0, "End".to_string())),
        "PAGEUP" | "PGUP" => Some((VK_PRIOR.0, "PageUp".to_string())),
        "PAGEDOWN" | "PGDN" => Some((VK_NEXT.0, "PageDown".to_string())),
        "UP" => Some((VK_UP.0, "Up".to_string())),
        "DOWN" => Some((VK_DOWN.0, "Down".to_string())),
        "LEFT" => Some((VK_LEFT.0, "Left".to_string())),
        "RIGHT" => Some((VK_RIGHT.0, "Right".to_string())),
        _ => None,
    }
}

fn vk_to_canonical_name(vk: u16) -> Option<String> {
    if (b'A' as u16..=b'Z' as u16).contains(&vk) || (b'0' as u16..=b'9' as u16).contains(&vk) {
        return Some((vk as u8 as char).to_string());
    }
    if (VK_F1.0..=VK_F24.0).contains(&vk) {
        return Some(format!("F{}", (vk - VK_F1.0) + 1));
    }
    let name = match vk {
        x if x == VK_RETURN.0 => "Enter",
        x if x == VK_SPACE.0 => "Space",
        x if x == VK_TAB.0 => "Tab",
        x if x == VK_BACK.0 => "Backspace",
        x if x == VK_DELETE.0 => "Delete",
        x if x == VK_INSERT.0 => "Insert",
        x if x == VK_HOME.0 => "Home",
        x if x == VK_END.0 => "End",
        x if x == VK_PRIOR.0 => "PageUp",
        x if x == VK_NEXT.0 => "PageDown",
        x if x == VK_UP.0 => "Up",
        x if x == VK_DOWN.0 => "Down",
        x if x == VK_LEFT.0 => "Left",
        x if x == VK_RIGHT.0 => "Right",
        x if x == VK_OEM_MINUS.0 => "-",
        x if x == VK_OEM_PLUS.0 => "=",
        x if x == VK_OEM_4.0 => "[",
        x if x == VK_OEM_6.0 => "]",
        x if x == VK_OEM_COMMA.0 => ",",
        x if x == VK_OEM_PERIOD.0 => ".",
        x if x == VK_OEM_2.0 => "/",
        x if x == VK_OEM_1.0 => ";",
        x if x == VK_OEM_7.0 => "'",
        x if x == VK_OEM_5.0 => "\\",
        x if x == VK_OEM_3.0 => "`",
        _ => return None,
    };
    Some(name.to_string())
}

// ── 冲突检测、保留键校验与实时缓存 ────────────────────────────────────────────

/// 全局快捷键实时绑定缓存（供工具栏 Tooltip 与当前截屏会话零 IO 瞬读）。
fn live_bindings_cache() -> &'static Mutex<HashMap<&'static str, String>> {
    static CACHE: OnceLock<Mutex<HashMap<&'static str, String>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(load_all_bindings_from_config_value(&load_capture_config_root())))
}

/// 从配置 JSON 快照解析全部 47 条命令的当前绑定值。
pub fn load_all_bindings_from_config_value(root: &Value) -> HashMap<&'static str, String> {
    let store = ConfigStore::from_value(root.clone());
    let mut map = HashMap::with_capacity(BINDING_COMMANDS.len());
    for c in BINDING_COMMANDS {
        let raw = store
            .get_value(c.config_path)
            .and_then(|v| v.as_str().map(str::to_string))
            .or_else(|| {
                c.legacy_path
                    .and_then(|lp| store.get_value(lp))
                    .and_then(|v| v.as_str().map(str::to_string))
            })
            .unwrap_or_else(|| c.default_key.to_string());
        let canon = ParsedBinding::parse(&raw)
            .map(|p| p.canonical)
            .unwrap_or(raw);
        map.insert(c.id, canon);
    }
    map
}

/// 刷新内存缓存以对齐磁盘 `config.json`。
pub fn refresh_live_bindings_from_disk() {
    let fresh = load_all_bindings_from_config_value(&load_capture_config_root());
    if let Ok(mut g) = live_bindings_cache().lock() {
        *g = fresh;
    }
}

/// 当前会话内通过 `CaptureBindingPopup` 显式改键产生的覆盖表（供 Tooltip 实时热更新且不破坏默认契约）。
fn live_override_cache() -> &'static Mutex<HashMap<&'static str, String>> {
    static OVERRIDES: OnceLock<Mutex<HashMap<&'static str, String>>> = OnceLock::new();
    OVERRIDES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 读取用户在快捷键编辑浮窗中显式自定义后的键帽文案（未显式改过返回 `None` 保持工具栏默认键帽）。
pub fn live_shortcut_override_label(id: &str) -> Option<String> {
    let g = live_override_cache().lock().ok()?;
    let raw = g.get(id)?;
    if raw.is_empty() {
        return None;
    }
    let zh = matches!(
        OverlayI18n::global().current_language(),
        t3k_i18n::UiLanguage::ZhCN | t3k_i18n::UiLanguage::ZhTW
    );
    let parsed = ParsedBinding::parse(raw)?;
    Some(parsed.display_label(zh))
}

/// 读取指定命令 ID 的当前键帽展示字符串（含默认与磁盘配置）。
#[allow(dead_code)]
pub fn live_shortcut_display_label(id: &str) -> Option<String> {
    let g = live_bindings_cache().lock().ok()?;
    let raw = g.get(id)?;
    if raw.is_empty() {
        return None;
    }
    let zh = matches!(
        OverlayI18n::global().current_language(),
        t3k_i18n::UiLanguage::ZhCN | t3k_i18n::UiLanguage::ZhTW
    );
    let parsed = ParsedBinding::parse(raw)?;
    Some(parsed.display_label(zh))
}

/// 1:1 复刻 `main:CaptureBindings.cpp:144-184` 校验单条新快捷键绑定是否合法/冲突。
pub fn validate_binding_assignment(
    cmd: &BindingCommand,
    candidate: &ParsedBinding,
    current_map: &HashMap<&'static str, String>,
    zh: bool,
) -> Result<(), String> {
    if !candidate.is_bound() {
        return Ok(());
    }
    if candidate.is_mouse_button() && cmd.scope != BindingScope::Shot {
        return Err(if zh {
            "仅截图界面动作支持鼠标键".to_string()
        } else {
            "Mouse buttons only supported in screenshot actions".to_string()
        });
    }
    // 1. 同场景冲突检查（含默认别名的默认态冲突）
    for other in BINDING_COMMANDS {
        if other.scope != cmd.scope || other.id == cmd.id {
            continue;
        }
        let other_val = current_map
            .get(other.id)
            .map(String::as_str)
            .unwrap_or(other.default_key);
        let other_alias = if other_val == other.default_key {
            other.alias
        } else {
            ""
        };
        if (!other_val.is_empty() && other_val.eq_ignore_ascii_case(&candidate.canonical))
            || (!other_alias.is_empty() && other_alias.eq_ignore_ascii_case(&candidate.canonical))
            || (candidate.canonical.eq_ignore_ascii_case(cmd.default_key)
                && !cmd.alias.is_empty()
                && other_val.eq_ignore_ascii_case(cmd.alias))
        {
            return Err(if zh {
                format!("已占用 · {}", other.title_zh)
            } else {
                format!("Used by {}", other.title_en)
            });
        }
    }
    if cmd.scope == BindingScope::Record {
        return Ok(());
    }
    // 2. 操作系统硬保留键
    if candidate.win
        || (candidate.alt && (candidate.vk == VK_F4.0 || candidate.vk == VK_TAB.0))
    {
        return Err(if zh {
            "此键为系统保留快捷键".to_string()
        } else {
            "Reserved by the operating system".to_string()
        });
    }
    // 3. 截屏画布保留交互键（对齐 `main:CaptureBindings.cpp:159-168`）
    if !candidate.is_mouse_button() && cmd.scope == BindingScope::Shot {
        let vk = candidate.vk;
        let bare = !candidate.ctrl && !candidate.alt;
        let is_arrow = vk == VK_LEFT.0 || vk == VK_UP.0 || vk == VK_RIGHT.0 || vk == VK_DOWN.0;
        let reserved = vk == VK_OEM_2.0
            || vk == VK_OEM_PERIOD.0
            || vk == VK_OEM_COMMA.0
            || vk == VK_TAB.0
            || vk == VK_SPACE.0
            || is_arrow
            || vk == VK_DELETE.0
            || (bare
                && (vk == b'C' as u16
                    || vk == b'K' as u16
                    || vk == VK_F2.0
                    || vk == VK_OEM_4.0
                    || vk == VK_OEM_6.0
                    || vk == VK_OEM_PLUS.0
                    || vk == VK_OEM_MINUS.0
                    || vk == b'A' as u16
                    || vk == b'W' as u16
                    || vk == b'S' as u16
                    || vk == b'D' as u16
                    || (b'1' as u16..=b'9' as u16).contains(&vk)))
            || candidate.canonical.eq_ignore_ascii_case("Ctrl+A")
            || candidate.canonical.eq_ignore_ascii_case("Shift+B")
            || candidate.canonical.eq_ignore_ascii_case("Alt+B");
        if reserved {
            return Err(if zh {
                "此键用于系统或选区操作".to_string()
            } else {
                "Reserved for system or selection".to_string()
            });
        }
    }
    Ok(())
}

/// 原子写盘并即时同步至当前截屏会话、内存缓存与宿主 IPC。
pub fn persist_and_sync_binding(cmd: &BindingCommand, canonical: &str) -> Result<(), String> {
    let cfg_path = resolve_sandbox_config_path();
    let existing = std::fs::read_to_string(&cfg_path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    let store = ConfigStore::from_value(existing);
    let _ = store.set_value(cmd.config_path, json!(canonical));
    if let Some(lp) = cmd.legacy_path {
        let _ = store.set_value(lp, json!(canonical));
    }
    let snap = store.snapshot();
    if let Some(parent) = cfg_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let bytes = serde_json::to_vec_pretty(&snap).map_err(|e| e.to_string())?;
    atomic_write_bytes(&cfg_path, &bytes, false).map_err(|e| e.to_string())?;

    if let Ok(mut g) = live_bindings_cache().lock() {
        g.insert(cmd.id, canonical.to_string());
    }
    if let Ok(mut ov_map) = live_override_cache().lock() {
        ov_map.insert(cmd.id, canonical.to_string());
    }
    // 立即同步回当前活跃截屏会话的运行期快捷键配置
    if let Ok(mut ov) = CaptureOverlayMultiMonitor::global().try_lock() {
        match cmd.id {
            "pin" => ov.runtime_prefs.action_shortcuts.pin = ShortcutBindingSpec::parse(canonical),
            "ocr" => ov.runtime_prefs.action_shortcuts.ocr = ShortcutBindingSpec::parse(canonical),
            "translate" => {
                ov.runtime_prefs.action_shortcuts.translate = ShortcutBindingSpec::parse(canonical);
            }
            "qrcode" => {
                ov.runtime_prefs.action_shortcuts.qr_code = ShortcutBindingSpec::parse(canonical);
            }
            "scroll" => {
                ov.runtime_prefs.action_shortcuts.scroll_capture =
                    ShortcutBindingSpec::parse(canonical);
            }
            _ => {}
        }
    }
    // 双向通知 P1 同步全局配置与录屏热键
    if OverlayIpcClient::global().has_pipe_session() {
        if cmd.scope == BindingScope::Record {
            let _ = OverlayIpcClient::global().notify_host(
                "hotkey.rebind",
                json!({ "name": cmd.id, "hotkey": canonical }),
            );
        }
        let _ = OverlayIpcClient::global().notify_host(
            "capture.shortcutsChanged",
            json!({
                "id": cmd.id,
                "path": cmd.config_path,
                "hotkey": canonical
            }),
        );
    }
    Ok(())
}

// ── 浮窗纯状态机与命中布局模型（与 Win32 解耦，完整支持单元测试） ────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindingHit {
    None,
    Close,
    RestoreOne,
    ResetScope,
    PrevPage,
    NextPage,
    Tab(usize),
    Row(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindingKeyResult {
    Ignored,
    Repaint,
    ClosePopup,
}

/// 快捷键编辑浮窗核心状态机（1:1 对齐 `main:CaptureBindingPopup.cpp::Editor`）。
pub struct BindingPopupState {
    pub scope: BindingScope,
    pub zh: bool,
    pub scale: f32,
    pub width_dip: i32,
    pub columns: usize,
    pub max_rows: usize,
    pub rows: usize,
    pub page: usize,
    pub hover: BindingHit,
    pub focus_row: usize,
    pub listening_cmd_id: Option<&'static str>,
    pub status: String,
    pub status_is_error: bool,
    pub work_area: RectI,
    pub anchor: RectI,
    pub bindings: HashMap<&'static str, String>,
    pub list: Vec<&'static BindingCommand>,
}

impl BindingPopupState {
    pub fn new(
        scope: BindingScope,
        zh: bool,
        scale: f32,
        work_area: RectI,
        anchor: RectI,
        bindings: HashMap<&'static str, String>,
    ) -> Self {
        let s = scale.clamp(0.85, 4.0);
        let avail_w = ((work_area.width() - 16) as f32 / s).floor() as i32;
        let columns = if avail_w >= 572 { 2 } else { 1 };
        let width_dip = avail_w.min(if columns == 2 { 584 } else { 360 }).max(320);
        let avail_rows = ((((work_area.height() - 16) as f32 / s).floor() as i32) - 134) / 37;
        let max_rows = avail_rows.clamp(2, 8) as usize;
        let mut st = Self {
            scope,
            zh,
            scale: s,
            width_dip,
            columns,
            max_rows,
            rows: max_rows,
            page: 0,
            hover: BindingHit::None,
            focus_row: 0,
            listening_cmd_id: None,
            status: String::new(),
            status_is_error: false,
            work_area,
            anchor,
            bindings,
            list: Vec::new(),
        };
        st.select_scope(scope, 0);
        st
    }

    #[inline]
    pub fn px(&self, dip: i32) -> i32 {
        (dip as f32 * self.scale).round() as i32
    }

    #[inline]
    pub fn height_dip(&self) -> i32 {
        134 + 37 * (self.rows as i32)
    }

    #[inline]
    pub fn capacity(&self) -> usize {
        (self.rows * self.columns).max(1)
    }

    #[inline]
    pub fn pages(&self) -> usize {
        self.list.len().div_ceil(self.capacity()).max(1)
    }

    #[inline]
    pub fn column_rows(&self) -> usize {
        let start = self.page * self.capacity();
        let count = self.list.len().saturating_sub(start).min(self.capacity());
        count.div_ceil(self.columns).max(1)
    }

    pub fn select_scope(&mut self, scope: BindingScope, page_idx: usize) {
        self.listening_cmd_id = None;
        self.status.clear();
        self.status_is_error = false;
        self.scope = scope;
        self.list = BINDING_COMMANDS
            .iter()
            .filter(|c| c.scope == scope)
            .collect();
        self.rows = self
            .list
            .len()
            .div_ceil(self.columns)
            .clamp(1, self.max_rows);
        self.page = page_idx.min(self.pages().saturating_sub(1));
        self.focus_row = 0;
        self.hover = BindingHit::None;
    }

    pub fn item_at_slot(&self, slot: usize) -> Option<&'static BindingCommand> {
        let idx = self.page * self.capacity() + slot;
        if slot < self.capacity() {
            self.list.get(idx).copied()
        } else {
            None
        }
    }

    /// 计算屏幕物理边界（优先统一停靠在锚点下方/上方，切 Tab 不上下乱跳）。
    pub fn compute_bounds(&self) -> RectI {
        let w = self.px(self.width_dip).max(100);
        let h = self.px(self.height_dip()).max(100);
        let max_x = self.work_area.left.max(self.work_area.right - w);
        let x = (self.anchor.right - w).clamp(self.work_area.left, max_x);
        let below = self.work_area.bottom - self.anchor.bottom;
        let above = self.anchor.top - self.work_area.top;
        let max_h = self.px(134 + 37 * (self.max_rows as i32));
        let y_raw = if below >= max_h + 8 || below >= above {
            self.anchor.bottom + 8
        } else {
            self.anchor.top - h - 8
        };
        let max_y = self.work_area.top.max(self.work_area.bottom - h);
        let y = y_raw.clamp(self.work_area.top, max_y);
        RectI::from_xywh(x, y, w, h)
    }

    pub fn rect_for_hit(&self, hit: BindingHit) -> RectF {
        let box_rc = |x: i32, y: i32, w: i32, h: i32| -> RectF {
            RectF::from_xywh(
                self.px(x) as f32,
                self.px(y) as f32,
                self.px(w) as f32,
                self.px(h) as f32,
            )
        };
        let hd = self.height_dip();
        match hit {
            BindingHit::Close => box_rc(self.width_dip - 42, 8, 30, 30),
            BindingHit::RestoreOne => box_rc(self.width_dip - 134, 8, 84, 30),
            BindingHit::ResetScope => box_rc(self.width_dip - 224, 8, 84, 30),
            BindingHit::PrevPage => box_rc(self.width_dip - 106, hd - 39, 28, 28),
            BindingHit::NextPage => box_rc(self.width_dip - 43, hd - 39, 28, 28),
            BindingHit::Tab(i) => {
                let w = (self.width_dip - 24) / 4;
                box_rc(12 + w * (i as i32), 46, w - 2, 30)
            }
            BindingHit::Row(slot) => {
                let w = (self.width_dip - 24) / (self.columns as i32);
                let split = self.column_rows();
                let col = (slot / split) as i32;
                let row = (slot % split) as i32;
                box_rc(12 + col * w, 84 + row * 37, w - 3, 34)
            }
            BindingHit::None => RectF::default(),
        }
    }

    pub fn hit_test(&self, pt: PointF) -> BindingHit {
        for hit in [
            BindingHit::Close,
            BindingHit::RestoreOne,
            BindingHit::ResetScope,
        ] {
            if self.rect_for_hit(hit).contains_point(pt) {
                return hit;
            }
        }
        if self.pages() > 1 {
            for hit in [BindingHit::PrevPage, BindingHit::NextPage] {
                if self.rect_for_hit(hit).contains_point(pt) {
                    return hit;
                }
            }
        }
        for i in 0..4 {
            let hit = BindingHit::Tab(i);
            if self.rect_for_hit(hit).contains_point(pt) {
                return hit;
            }
        }
        for slot in 0..self.capacity() {
            if self.item_at_slot(slot).is_none() {
                break;
            }
            let hit = BindingHit::Row(slot);
            if self.rect_for_hit(hit).contains_point(pt) {
                return hit;
            }
        }
        BindingHit::None
    }

    pub fn apply_binding_in_memory(
        &mut self,
        cmd: &BindingCommand,
        parsed: &ParsedBinding,
    ) -> Result<(), String> {
        validate_binding_assignment(cmd, parsed, &self.bindings, self.zh)?;
        self.bindings.insert(cmd.id, parsed.canonical.clone());
        self.listening_cmd_id = None;
        self.status_is_error = false;
        self.status = if self.zh {
            "已保存".to_string()
        } else {
            "Saved".to_string()
        };
        Ok(())
    }

    /// 处理浮窗内键盘按键事件（含录制态与常规导航态，`persist_cb` 负责实际写盘同步）。
    pub fn handle_key_event<F>(
        &mut self,
        vk: u16,
        ctrl: bool,
        shift: bool,
        alt: bool,
        win: bool,
        mut persist_cb: F,
    ) -> BindingKeyResult
    where
        F: FnMut(&BindingCommand, &str) -> Result<(), String>,
    {
        if vk == VK_ESCAPE.0 {
            if self.listening_cmd_id.is_some() {
                self.listening_cmd_id = None;
                self.status.clear();
                self.status_is_error = false;
                return BindingKeyResult::Repaint;
            }
            return BindingKeyResult::ClosePopup;
        }
        if let Some(listen_id) = self.listening_cmd_id {
            if matches!(
                vk,
                x if x == VK_CONTROL.0
                    || x == VK_SHIFT.0
                    || x == VK_MENU.0
                    || x == VK_LWIN.0
                    || x == VK_RWIN.0
            ) {
                return BindingKeyResult::Ignored;
            }
            let Some(cmd) = BINDING_COMMANDS.iter().find(|c| c.id == listen_id) else {
                self.listening_cmd_id = None;
                return BindingKeyResult::Repaint;
            };
            let parsed = if vk == VK_BACK.0 && !ctrl && !alt && !shift && !win {
                Some(ParsedBinding::default())
            } else {
                ParsedBinding::from_vk(vk, ctrl, shift, alt, win)
            };
            match parsed {
                Some(p) => match self.apply_binding_in_memory(cmd, &p) {
                    Ok(()) => {
                        if let Err(err) = persist_cb(cmd, &p.canonical) {
                            self.status_is_error = true;
                            self.status = err;
                        }
                    }
                    Err(err) => {
                        self.listening_cmd_id = None;
                        self.status_is_error = true;
                        self.status = err;
                    }
                },
                None => {
                    self.status_is_error = true;
                    self.status = if self.zh {
                        "不支持该按键".to_string()
                    } else {
                        "Unsupported key".to_string()
                    };
                }
            }
            return BindingKeyResult::Repaint;
        }

        // 非录制态键盘导航
        match vk {
            x if x == VK_RETURN.0 || x == VK_SPACE.0 => {
                if let Some(cmd) = self.item_at_slot(self.focus_row) {
                    self.listening_cmd_id = Some(cmd.id);
                    self.status.clear();
                    self.status_is_error = false;
                    return BindingKeyResult::Repaint;
                }
            }
            x if x == VK_NEXT.0 => {
                if self.page + 1 < self.pages() {
                    self.select_scope(self.scope, self.page + 1);
                    return BindingKeyResult::Repaint;
                }
            }
            x if x == VK_PRIOR.0 => {
                if self.page > 0 {
                    self.select_scope(self.scope, self.page - 1);
                    return BindingKeyResult::Repaint;
                }
            }
            x if x == VK_UP.0 => {
                if self.focus_row > 0 {
                    self.focus_row -= 1;
                    return BindingKeyResult::Repaint;
                }
            }
            x if x == VK_DOWN.0 || x == VK_TAB.0 => {
                if self.item_at_slot(self.focus_row + 1).is_some() {
                    self.focus_row += 1;
                    return BindingKeyResult::Repaint;
                }
            }
            x if x == VK_LEFT.0 => {
                let step = self.column_rows();
                if self.focus_row >= step {
                    self.focus_row -= step;
                    return BindingKeyResult::Repaint;
                }
            }
            x if x == VK_RIGHT.0 => {
                let step = self.column_rows();
                if self.item_at_slot(self.focus_row + step).is_some() {
                    self.focus_row += step;
                    return BindingKeyResult::Repaint;
                }
            }
            _ => {}
        }
        BindingKeyResult::Ignored
    }
}

// ── Win32 独立原生无边框微晶玻璃浮窗实现 ──────────────────────────────────────

static BINDING_POPUP_HWND: AtomicIsize = AtomicIsize::new(0);
static BINDING_CLASS_REGISTERED: AtomicBool = AtomicBool::new(false);

struct PendingOpenRequest {
    owner: isize,
    scope: BindingScope,
    anchor: RectI,
}

thread_local! {
    static PENDING_OPEN: RefCell<Option<PendingOpenRequest>> = const { RefCell::new(None) };
}

/// 查询原生快捷键编辑浮窗当前是否展开（供截图覆盖层焦点守卫 `WM_ACTIVATE` 查询，放行焦点绝不抢焦！）。
#[inline]
pub fn is_binding_popup_open() -> bool {
    let raw = BINDING_POPUP_HWND.load(Ordering::Acquire);
    raw != 0 && unsafe { IsWindow(Some(HWND(raw as *mut c_void))) }.as_bool()
}

/// 关闭正在显示的快捷键编辑浮窗（例如外部强制关闭截图覆盖层时调用）。
pub fn close_binding_popup() {
    let raw = BINDING_POPUP_HWND.load(Ordering::Acquire);
    if raw != 0 {
        let h = HWND(raw as *mut c_void);
        if unsafe { IsWindow(Some(h)) }.as_bool() {
            unsafe {
                let _ = DestroyWindow(h);
            }
        }
    }
}

/// 异步排程在 UI 线程无锁状态下打开快捷键浮窗（供 `popover_customizer.rs` 在持有锁期间安全调用）。
pub fn schedule_open_binding_popup(owner: HWND, scope: BindingScope, anchor: RectI) {
    PENDING_OPEN.with(|cell| {
        *cell.borrow_mut() = Some(PendingOpenRequest {
            owner: owner.0 as isize,
            scope,
            anchor,
        });
    });
    if !owner.0.is_null() {
        unsafe {
            let _ = PostMessageW(
                Some(owner),
                WM_APP_OPEN_BINDING_POPUP,
                WPARAM(scope as usize),
                LPARAM(0),
            );
        }
    }
}

/// 消费排程并立刻弹出快捷键浮窗（由 `wndproc.rs` 处理 `WM_APP_OPEN_BINDING_POPUP` 时调用）。
pub fn flush_scheduled_binding_popup_open() {
    let req = PENDING_OPEN.with(|cell| cell.borrow_mut().take());
    if let Some(r) = req {
        open_binding_popup(HWND(r.owner as *mut c_void), r.scope, r.anchor);
    }
}

struct PopupWindowHost {
    hwnd: HWND,
    owner: HWND,
    state: BindingPopupState,
    paused_global_hotkeys: bool,
    recapture_owner: bool,
}

impl PopupWindowHost {
    fn sync_hotkey_pause(&mut self, want_paused: bool) {
        if want_paused == self.paused_global_hotkeys {
            return;
        }
        self.paused_global_hotkeys = want_paused;
        if OverlayIpcClient::global().has_pipe_session() {
            let _ = OverlayIpcClient::global().notify_host(
                "hotkey.setPaused",
                json!({ "paused": want_paused }),
            );
        }
    }

    fn resize_and_round(&self) {
        let r = self.state.compute_bounds();
        let w = r.width().max(1);
        let h = r.height().max(1);
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                None,
                r.left,
                r.top,
                w,
                h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        let _ = apply_universal_rounded_corners(self.hwnd, w, h, self.state.px(14));
    }

    fn handle_click(&mut self, hit: BindingHit) -> bool {
        match hit {
            BindingHit::Close => {
                unsafe {
                    let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
                false
            }
            BindingHit::RestoreOne => {
                self.sync_hotkey_pause(false);
                if let Some(cmd) = self.state.item_at_slot(self.state.focus_row) {
                    let parsed = ParsedBinding::parse(cmd.default_key).unwrap_or_default();
                    match self.state.apply_binding_in_memory(cmd, &parsed) {
                        Ok(()) => {
                            if let Err(err) = persist_and_sync_binding(cmd, &parsed.canonical) {
                                self.state.status_is_error = true;
                                self.state.status = err;
                            }
                        }
                        Err(err) => {
                            self.state.status_is_error = true;
                            self.state.status = err;
                        }
                    }
                }
                true
            }
            BindingHit::ResetScope => {
                self.sync_hotkey_pause(false);
                let scope_cmds: Vec<&'static BindingCommand> = self.state.list.clone();
                let mut err_msg: Option<String> = None;
                for cmd in scope_cmds {
                    let canon = ParsedBinding::parse(cmd.default_key)
                        .map(|p| p.canonical)
                        .unwrap_or_default();
                    self.state.bindings.insert(cmd.id, canon.clone());
                    if let Err(e) = persist_and_sync_binding(cmd, &canon) {
                        err_msg = Some(e);
                    }
                }
                self.state.listening_cmd_id = None;
                if let Some(e) = err_msg {
                    self.state.status_is_error = true;
                    self.state.status = e;
                } else {
                    self.state.status_is_error = false;
                    self.state.status = if self.state.zh {
                        "已恢复本类默认快捷键".to_string()
                    } else {
                        "Scope shortcuts reset to defaults".to_string()
                    };
                }
                true
            }
            BindingHit::PrevPage => {
                if self.state.page > 0 {
                    self.sync_hotkey_pause(false);
                    self.state.select_scope(self.state.scope, self.state.page - 1);
                    return true;
                }
                false
            }
            BindingHit::NextPage => {
                if self.state.page + 1 < self.state.pages() {
                    self.sync_hotkey_pause(false);
                    self.state.select_scope(self.state.scope, self.state.page + 1);
                    return true;
                }
                false
            }
            BindingHit::Tab(i) => {
                if let Some(sc) = BindingScope::from_index(i) {
                    let old_rows = self.state.rows;
                    self.sync_hotkey_pause(false);
                    self.state.select_scope(sc, 0);
                    if old_rows != self.state.rows {
                        self.resize_and_round();
                    }
                    return true;
                }
                false
            }
            BindingHit::Row(slot) => {
                if let Some(cmd) = self.state.item_at_slot(slot) {
                    self.state.focus_row = slot;
                    self.state.listening_cmd_id = Some(cmd.id);
                    self.state.status.clear();
                    self.state.status_is_error = false;
                    self.sync_hotkey_pause(true);
                    return true;
                }
                false
            }
            BindingHit::None => {
                if self.state.listening_cmd_id.is_some() {
                    self.state.listening_cmd_id = None;
                    self.sync_hotkey_pause(false);
                    return true;
                }
                false
            }
        }
    }

    fn handle_mouse_binding(&mut self, canonical_name: &'static str) -> bool {
        let Some(listen_id) = self.state.listening_cmd_id else {
            return false;
        };
        let Some(cmd) = BINDING_COMMANDS.iter().find(|c| c.id == listen_id) else {
            return false;
        };
        let Some(parsed) = ParsedBinding::parse(canonical_name) else {
            return false;
        };
        self.sync_hotkey_pause(false);
        match self.state.apply_binding_in_memory(cmd, &parsed) {
            Ok(()) => {
                if let Err(err) = persist_and_sync_binding(cmd, &parsed.canonical) {
                    self.state.status_is_error = true;
                    self.state.status = err;
                }
            }
            Err(err) => {
                self.state.listening_cmd_id = None;
                self.state.status_is_error = true;
                self.state.status = err;
            }
        }
        true
    }

    fn paint(&self, dc: HDC) {
        let mut rc = RECT::default();
        if unsafe { GetClientRect(self.hwnd, &mut rc) }.is_err() {
            return;
        }
        let w = rc.right - rc.left;
        let h = rc.bottom - rc.top;
        if w <= 0 || h <= 0 {
            return;
        }

        let mem_dc = unsafe { CreateCompatibleDC(Some(dc)) };
        if mem_dc.is_invalid() {
            return;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let Ok(dib) =
            (unsafe { CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) })
        else {
            unsafe {
                let _ = DeleteDC(mem_dc);
            }
            return;
        };
        let old_bmp: HGDIOBJ = unsafe { SelectObject(mem_dc, dib.into()) };

        let _ = with_overlay_gfx(|gfx| {
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            if let Ok(dc_rt) = unsafe { gfx.d2d_factory.CreateDCRenderTarget(&props) }
                && unsafe { dc_rt.BindDC(mem_dc, &rc) }.is_ok()
                && let Ok(rt) = dc_rt.cast::<ID2D1RenderTarget>()
            {
                let snap = OverlayThemeHub::global().snapshot();
                let pal = OverlayThemeHub::global().current_palette();
                let fstyle = OverlayThemeHub::global().current_floating_style();
                let mat = to_graphics_material(snap.surface_material);
                let caps = RuntimeCapabilitiesHub::global().snapshot();
                unsafe {
                    rt.BeginDraw();
                }
                draw_binding_popup_d2d(
                    gfx,
                    &rt,
                    &self.state,
                    w as f32,
                    h as f32,
                    &pal,
                    fstyle,
                    mat,
                    caps.transparency_enabled,
                );
                let _ = unsafe { rt.EndDraw(None, None) };
                let _ = unsafe { GdiFlush() };
            }
        });

        unsafe {
            let _ = BitBlt(dc, 0, 0, w, h, Some(mem_dc), 0, 0, SRCCOPY);
            let _ = SelectObject(mem_dc, old_bmp);
            let _ = DeleteObject(dib.into());
            let _ = DeleteDC(mem_dc);
        }
    }
}

/// 绘制原生快捷键编辑浮窗完整界面（1:1 复刻 `main:CaptureBindingPopup.cpp:225-418`，兼容深浅与高对比度）。
#[allow(clippy::too_many_arguments)]
fn draw_binding_popup_d2d(
    gfx: &crate::render::d2d::SharedGraphics,
    rt: &ID2D1RenderTarget,
    st: &BindingPopupState,
    w: f32,
    h: f32,
    pal: &ThemePalette,
    fstyle: FloatingOverlayStyle,
    material: t3k_graphics::SurfaceMaterial,
    transparency_enabled: bool,
) {
    let s = st.scale;
    let is_dark = pal.is_dark;
    let is_hc = pal.is_high_contrast;
    let zh = st.zh;

    // 1. 面板微晶底板（不透明实底防穿透 + 顶部微光环与精边）
    let mut opaque_pal = *pal;
    opaque_pal.panel_bg = pal.panel_bg.with_alpha(1.0);
    let gp_style = GlassPanelStyle {
        is_dark,
        shadow_scale: 0.0, // 独立顶层圆角窗口不需内缩投影
        fast_interactive_mode: true,
        overlay_style: fstyle,
        material,
    };
    draw_glass_panel(
        rt,
        RectF::new(0.0, 0.0, w, h),
        14.0 * s,
        &gp_style,
        &opaque_pal,
        None,
        transparency_enabled,
    );

    let title_font = (14.0 * s).max(12.0);
    let body_font = (12.8 * s).max(11.8);
    let tab_font = (12.2 * s).max(11.8);
    let key_font = (11.8 * s).max(11.8);

    // 2. 顶栏标题、「重置本类」「恢复此项」胶囊与矢量关闭叉
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        if zh { "编辑快捷键" } else { "Shortcuts" },
        RectF::new(
            st.px(16) as f32,
            st.px(8) as f32,
            st.px(st.width_dip - 230) as f32,
            st.px(38) as f32,
        ),
        pal.primary_text,
        title_font,
        TextWeight::SemiBold,
        TextAlign::Leading,
        TextParaAlign::Center,
        &TextDrawOptions {
            respect_text_scale: false,
            wrap: false,
            ellipsis: true,
            ..Default::default()
        },
    );

    let draw_header_pill = |hit: BindingHit, label: &str| {
        let rc = st.rect_for_hit(hit).inset(2.0 * s, 3.0 * s);
        let hovered = st.hover == hit;
        let bg = if hovered {
            pal.hover_bg
        } else if is_hc {
            pal.chip_bg
        } else if is_dark {
            ColorF::rgba(1.0, 1.0, 1.0, 0.055)
        } else {
            ColorF::rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.045)
        };
        let rim = if is_hc {
            if hovered { pal.accent_border } else { pal.chip_border }
        } else if is_dark {
            ColorF::rgba(1.0, 1.0, 1.0, 0.12)
        } else {
            ColorF::rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.10)
        };
        let rr = rounded_rect(rect_f_to_d2d(rc), 7.0 * s);
        if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(bg), None) } {
            unsafe { rt.FillRoundedRectangle(&rr, &br) };
        }
        if let Ok(rb) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(rim), None) } {
            unsafe { rt.DrawRoundedRectangle(&rr, &rb, 0.85 * s, None) };
        }
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            label,
            rc,
            if hovered { pal.primary_text } else { pal.secondary_text },
            tab_font,
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Center,
            &TextDrawOptions {
                respect_text_scale: false,
                wrap: false,
                ..Default::default()
            },
        );
    };
    draw_header_pill(BindingHit::ResetScope, if zh { "重置本类" } else { "Reset tab" });
    draw_header_pill(BindingHit::RestoreOne, if zh { "恢复此项" } else { "Reset key" });

    let close_rc = st.rect_for_hit(BindingHit::Close);
    if st.hover == BindingHit::Close
        && let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(pal.hover_bg), None) }
    {
        unsafe { rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(close_rc), 7.0 * s), &br) };
    }
    let ccx = (close_rc.left + close_rc.right) * 0.5;
    let ccy = (close_rc.top + close_rc.bottom) * 0.5;
    let half = 9.0 * s;
    render_vector_icon_d2d(
        gfx,
        rt,
        VectorIconId::ActionClose,
        RectF::new(ccx - half, ccy - half, ccx + half, ccy + half),
        if st.hover == BindingHit::Close {
            pal.icon_hover
        } else {
            pal.icon_default
        },
        None,
    );

    // 3. 顶部 4 场景现代微凹分段控制条
    let t0 = st.rect_for_hit(BindingHit::Tab(0));
    let t3 = st.rect_for_hit(BindingHit::Tab(3));
    let track_rc = RectF::new(
        t0.left - 2.0 * s,
        t0.top - 2.0 * s,
        t3.right + 2.0 * s,
        t3.bottom + 2.0 * s,
    );
    draw_segmented_track_themed_d2d(rt, track_rc, 9.0 * s, s, pal);
    for (i, scope) in BindingScope::ALL.iter().enumerate() {
        let tab_rc = st.rect_for_hit(BindingHit::Tab(i));
        let active = *scope == st.scope;
        if active {
            draw_segmented_active_card_themed_d2d(rt, tab_rc, 7.0 * s, s, pal);
        } else if st.hover == BindingHit::Tab(i)
            && let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(pal.hover_bg), None) }
        {
            unsafe { rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(tab_rc), 7.0 * s), &br) };
        }
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            scope.tab_label(zh),
            tab_rc,
            if active { pal.accent_text } else { pal.secondary_text },
            tab_font,
            if active { TextWeight::SemiBold } else { TextWeight::Medium },
            TextAlign::Center,
            TextParaAlign::Center,
            &TextDrawOptions {
                respect_text_scale: false,
                wrap: false,
                ..Default::default()
            },
        );
    }

    // 4. 双列/单列轻卡分组底槽
    let col_w = ((st.width_dip - 24) / (st.columns as i32)) as f32 * s;
    let card_top = st.px(80) as f32;
    let card_bot = st.px(84 + (st.rows as i32) * 37 + 1) as f32;
    let card_bg = if is_hc {
        pal.panel_bg
    } else if is_dark {
        ColorF::rgba(1.0, 1.0, 1.0, 0.045)
    } else {
        ColorF::rgba(1.0, 1.0, 1.0, 0.84)
    };
    let card_rim = if is_hc {
        pal.panel_border
    } else if is_dark {
        ColorF::rgba(1.0, 1.0, 1.0, 0.08)
    } else {
        ColorF::rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.068)
    };
    for c in 0..st.columns {
        let cl = st.px(12) as f32 + (c as f32) * col_w;
        let card_rc = RectF::new(cl, card_top, cl + col_w - 4.0 * s, card_bot);
        let rr = rounded_rect(rect_f_to_d2d(card_rc), 10.0 * s);
        if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(card_bg), None) } {
            unsafe { rt.FillRoundedRectangle(&rr, &br) };
        }
        if let Ok(rb) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(card_rim), None) } {
            unsafe { rt.DrawRoundedRectangle(&rr, &rb, 0.85 * s, None) };
        }
    }

    // 5. 逐行渲染命令名与微晶实体键帽
    let keycap_bg = if is_hc {
        pal.chip_bg
    } else if is_dark {
        ColorF::rgb_u8(44, 49, 60, 0.95)
    } else {
        ColorF::rgba(1.0, 1.0, 1.0, 0.96)
    };
    let keycap_rim = if is_hc {
        pal.chip_border
    } else if is_dark {
        ColorF::rgba(1.0, 1.0, 1.0, 0.14)
    } else {
        ColorF::rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.13)
    };
    let shadow_col = if is_dark {
        ColorF::rgba(0.0, 0.0, 0.0, 0.28)
    } else {
        ColorF::rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.09)
    };

    for slot in 0..st.capacity() {
        let Some(cmd) = st.item_at_slot(slot) else {
            break;
        };
        let r = st.rect_for_hit(BindingHit::Row(slot));
        let row_bg = RectF::new(r.left + 3.0 * s, r.top + 1.0 * s, r.right - 4.0 * s, r.bottom - 1.0 * s);
        let active = st.listening_cmd_id == Some(cmd.id);
        if active {
            draw_button_pill(
                rt,
                row_bg,
                7.5 * s,
                &ButtonPillState {
                    is_hovered: false,
                    is_active: true,
                    is_danger: false,
                    is_confirm: false,
                    alpha: 1.0,
                },
                pal,
            );
        } else if (st.hover == BindingHit::Row(slot) || st.focus_row == slot)
            && let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(pal.hover_bg), None) }
        {
            unsafe { rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(row_bg), 7.5 * s), &br) };
        }

        let key_text = if active {
            if zh { "请按键…".to_string() } else { "Press keys…".to_string() }
        } else {
            let raw = st
                .bindings
                .get(cmd.id)
                .map(String::as_str)
                .unwrap_or(cmd.default_key);
            ParsedBinding::parse(raw)
                .map(|p| p.display_label(zh))
                .unwrap_or_else(|| if raw.is_empty() { "—".to_string() } else { raw.to_string() })
        };
        let est_w = (key_text.chars().count() as f32) * 7.6 * s + 18.0 * s;
        let cap_w = est_w.clamp(44.0 * s, 144.0 * s);
        let cap_rc = RectF::new(
            row_bg.right - 6.0 * s - cap_w,
            row_bg.top + 4.0 * s,
            row_bg.right - 6.0 * s,
            row_bg.bottom - 4.0 * s,
        );
        if active {
            draw_button_pill(
                rt,
                cap_rc,
                6.5 * s,
                &ButtonPillState {
                    is_hovered: false,
                    is_active: false,
                    is_danger: false,
                    is_confirm: true,
                    alpha: 1.0,
                },
                pal,
            );
        } else {
            if !is_hc
                && let Ok(sh) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(shadow_col), None) }
            {
                let sh_rc = RectF::new(cap_rc.left, cap_rc.top + 0.8 * s, cap_rc.right, cap_rc.bottom + 1.0 * s);
                unsafe { rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(sh_rc), 6.5 * s), &sh) };
            }
            let rr = rounded_rect(rect_f_to_d2d(cap_rc), 6.5 * s);
            if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(keycap_bg), None) } {
                unsafe { rt.FillRoundedRectangle(&rr, &br) };
            }
            if let Ok(rb) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(keycap_rim), None) } {
                unsafe { rt.DrawRoundedRectangle(&rr, &rb, 0.85 * s, None) };
            }
        }
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &key_text,
            cap_rc,
            if active { pal.on_accent } else { pal.primary_text },
            key_font,
            TextWeight::SemiBold,
            TextAlign::Center,
            TextParaAlign::Center,
            &TextDrawOptions {
                respect_text_scale: false,
                wrap: false,
                ellipsis: true,
                ..Default::default()
            },
        );
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            cmd.title(zh),
            RectF::new(row_bg.left + 9.0 * s, row_bg.top, cap_rc.left - 6.0 * s, row_bg.bottom),
            pal.primary_text,
            body_font,
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Center,
            &TextDrawOptions {
                respect_text_scale: false,
                wrap: false,
                ellipsis: true,
                ..Default::default()
            },
        );
    }

    // 6. 底部分隔线、状态/冲突提示与分页控件
    draw_popover_divider_themed_d2d(
        rt,
        st.px(14) as f32,
        st.px(st.width_dip - 14) as f32,
        st.px(st.height_dip() - 44) as f32,
        s,
        pal,
    );
    let prev_rc = st.rect_for_hit(BindingHit::PrevPage);
    if st.pages() > 1 {
        let next_rc = st.rect_for_hit(BindingHit::NextPage);
        if st.hover == BindingHit::PrevPage
            && let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(pal.hover_bg), None) }
        {
            unsafe { rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(prev_rc), 6.5 * s), &br) };
        }
        if st.hover == BindingHit::NextPage
            && let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(pal.hover_bg), None) }
        {
            unsafe { rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(next_rc), 6.5 * s), &br) };
        }
        let draw_pg = |rc: RectF, txt: &str, col: ColorF| {
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                txt,
                rc,
                col,
                tab_font,
                TextWeight::SemiBold,
                TextAlign::Center,
                TextParaAlign::Center,
                &TextDrawOptions {
                    respect_text_scale: false,
                    wrap: false,
                    ..Default::default()
                },
            );
        };
        draw_pg(prev_rc, "<", if st.page > 0 { pal.primary_text } else { pal.muted_text });
        draw_pg(
            next_rc,
            ">",
            if st.page + 1 < st.pages() {
                pal.primary_text
            } else {
                pal.muted_text
            },
        );
        let page_str = format!("{} / {}", st.page + 1, st.pages());
        draw_pg(
            RectF::new(prev_rc.right, prev_rc.top, next_rc.left, next_rc.bottom),
            &page_str,
            pal.muted_text,
        );
    }

    let default_hint = if st.listening_cmd_id.is_some() {
        if zh {
            "按下组合键 · 退格解绑 · Esc 取消"
        } else {
            "Press keys · Backspace clears · Esc cancels"
        }
    } else if st.pages() > 1 {
        if zh {
            "点击一项修改 · 滚轮翻页 · Esc 返回截屏"
        } else {
            "Click to change · Scroll for more · Esc returns"
        }
    } else if zh {
        "点击一项修改快捷键 · Esc 返回截屏"
    } else {
        "Click an action to change its shortcut · Esc returns"
    };
    let footer_txt = if st.status.is_empty() {
        default_hint
    } else {
        st.status.as_str()
    };
    let footer_col = if st.status.is_empty() {
        pal.muted_text
    } else if st.status_is_error {
        pal.danger_text
    } else {
        pal.accent_text
    };
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        footer_txt,
        RectF::new(
            st.px(16) as f32,
            prev_rc.top,
            if st.pages() > 1 {
                prev_rc.left - 4.0 * s
            } else {
                st.px(st.width_dip - 16) as f32
            },
            prev_rc.bottom,
        ),
        footer_col,
        key_font,
        TextWeight::Medium,
        TextAlign::Leading,
        TextParaAlign::Center,
        &TextDrawOptions {
            respect_text_scale: false,
            wrap: false,
            ellipsis: true,
            ..Default::default()
        },
    );
}

#[inline]
fn is_vk_down_now(vk: u16) -> bool {
    unsafe { (GetKeyState(vk as i32) as u16 & 0x8000) != 0 }
}

unsafe extern "system" fn binding_popup_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut PopupWindowHost;
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let host = unsafe { &mut *ptr };
    match msg {
        WM_SETFOCUS => {
            // 快捷键录制浮窗禁绑 IME，彻底防止中文输入法劫持按键
            unsafe {
                let _ = ImmAssociateContextEx(hwnd, HIMC::default(), 0);
            }
            LRESULT(0)
        }
        WM_SHOWWINDOW => {
            if wparam.0 == 0 && lparam.0 == 1 {
                unsafe {
                    let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = unsafe { BeginPaint(hwnd, &mut ps) };
            host.paint(dc);
            let _ = unsafe { EndPaint(hwnd, &ps) };
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let hit = host.state.hit_test(PointF::new(x, y));
            let cursor = if hit == BindingHit::None {
                IDC_ARROW
            } else {
                IDC_HAND
            };
            if let Ok(hc) = unsafe { LoadCursorW(None, cursor) } {
                unsafe {
                    let _ = SetCursor(Some(hc));
                }
            }
            if hit != host.state.hover {
                host.state.hover = hit;
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let hit = host.state.hit_test(PointF::new(x, y));
            if host.handle_click(hit) {
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            }
            LRESULT(0)
        }
        WM_MBUTTONDOWN => {
            if host.handle_mouse_binding("MouseMiddle") {
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            }
            LRESULT(0)
        }
        WM_XBUTTONDOWN => {
            let xbtn = ((wparam.0 >> 16) & 0xFFFF) as u16;
            let name = if xbtn == 2 { "MouseX2" } else { "MouseX1" };
            if host.handle_mouse_binding(name) {
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            }
            LRESULT(1)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as u16) as i16;
            let hit = if delta > 0 {
                BindingHit::PrevPage
            } else {
                BindingHit::NextPage
            };
            if host.handle_click(hit) {
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            }
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let is_repeat = (lparam.0 & (1isize << 30)) != 0;
            if !is_repeat {
                let vk = crate::capture::live_window::resolve_capture_shortcut_vk(
                    hwnd,
                    wparam.0 as u16,
                    lparam.0,
                    false,
                );
                let ctrl = is_vk_down_now(VK_CONTROL.0);
                let shift = is_vk_down_now(VK_SHIFT.0);
                let alt = is_vk_down_now(VK_MENU.0);
                let win = is_vk_down_now(VK_LWIN.0) || is_vk_down_now(VK_RWIN.0);
                let res = host
                    .state
                    .handle_key_event(vk, ctrl, shift, alt, win, persist_and_sync_binding);
                host.sync_hotkey_pause(host.state.listening_cmd_id.is_some());
                match res {
                    BindingKeyResult::ClosePopup => unsafe {
                        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                    },
                    BindingKeyResult::Repaint => {
                        let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                    }
                    BindingKeyResult::Ignored => {}
                }
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                unsafe {
                    let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            LRESULT(0)
        }
        WM_NCDESTROY => {
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            BINDING_POPUP_HWND.store(0, Ordering::Release);
            let mut boxed = unsafe { Box::from_raw(ptr) };
            boxed.sync_hotkey_pause(false);
            let owner = boxed.owner;
            let recapture = boxed.recapture_owner;
            drop(boxed);
            if !owner.0.is_null() && unsafe { IsWindowVisible(owner) }.as_bool() {
                unsafe {
                    let _ = SetForegroundWindow(owner);
                    let _ = SetFocus(Some(owner));
                    if recapture && GetForegroundWindow() == owner {
                        let _ = SetCapture(owner);
                    }
                }
                if crate::capture::live_window::is_capture_overlay_active() {
                    crate::capture::live_window::render_capture_overlay_frame();
                    crate::capture::live_window::sync_shortcut_hint_for_current_state();
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// 在截图或录屏现场原地弹出独立无边框原生快捷键编辑浮窗（绝不退出当前截屏/录屏！）。
pub fn open_binding_popup(owner: HWND, scope: BindingScope, anchor: RectI) {
    if is_binding_popup_open() {
        close_binding_popup();
    }
    let Ok(hmod) = (unsafe { windows::Win32::System::LibraryLoader::GetModuleHandleW(PCWSTR::null()) }) else {
        return;
    };
    let hinst = windows::Win32::Foundation::HINSTANCE(hmod.0);
    let cls_w = to_wide_null(CLASS_CAPTURE_BINDING_POPUP);
    if !BINDING_CLASS_REGISTERED.swap(true, Ordering::AcqRel) {
        let wc = WNDCLASSW {
            lpfnWndProc: Some(binding_popup_wnd_proc),
            hInstance: hinst,
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
            lpszClassName: PCWSTR(cls_w.as_ptr()),
            ..Default::default()
        };
        let _ = unsafe { RegisterClassW(&wc) };
    }

    let anchor_rc = RECT {
        left: anchor.left,
        top: anchor.top,
        right: anchor.right.max(anchor.left + 1),
        bottom: anchor.bottom.max(anchor.top + 1),
    };
    let hmon = unsafe { MonitorFromRect(&anchor_rc, MONITOR_DEFAULTTONEAREST) };
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let work_area = if unsafe { GetMonitorInfoW(hmon, &mut mi) }.as_bool() {
        RectI::new(mi.rcWork.left, mi.rcWork.top, mi.rcWork.right, mi.rcWork.bottom)
    } else {
        RectI::new(0, 0, 1920, 1080)
    };
    let ui_scale = compute_effective_ui_scale_for_point((
        (anchor.left + anchor.right) / 2,
        (anchor.top + anchor.bottom) / 2,
    ))
    .clamp(1.0, 3.0);
    let zh = matches!(
        OverlayI18n::global().current_language(),
        t3k_i18n::UiLanguage::ZhCN | t3k_i18n::UiLanguage::ZhTW
    );
    refresh_live_bindings_from_disk();
    let initial_map = live_bindings_cache()
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();

    let state = BindingPopupState::new(scope, zh, ui_scale, work_area, anchor, initial_map);
    let title_w = to_wide_null("Shortcuts");
    let owner_opt = (!owner.0.is_null() && unsafe { IsWindow(Some(owner)) }.as_bool()).then_some(owner);
    let Ok(hwnd) = (unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            PCWSTR(cls_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            WS_POPUP,
            0,
            0,
            1,
            1,
            owner_opt,
            None,
            Some(hinst),
            None,
        )
    }) else {
        return;
    };

    let recapture_owner = owner_opt.is_some_and(|o| unsafe { GetCapture() } == o);
    if recapture_owner {
        unsafe {
            let _ = ReleaseCapture();
        }
    }
    crate::capture_visibility::apply_category_display_affinity(
        hwnd,
        crate::capture_visibility::OverlayCaptureVisibilityCategory::CaptureAndAssist,
    );
    let host = Box::new(PopupWindowHost {
        hwnd,
        owner: owner_opt.unwrap_or_default(),
        state,
        paused_global_hotkeys: false,
        recapture_owner,
    });
    host.resize_and_round();
    BINDING_POPUP_HWND.store(hwnd.0 as isize, Ordering::Release);
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(host) as isize);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(hwnd));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_bindings_map() -> HashMap<&'static str, String> {
        BINDING_COMMANDS
            .iter()
            .map(|c| (c.id, c.default_key.to_string()))
            .collect()
    }

    #[test]
    fn binding_commands_cover_all_four_scopes_matching_main() {
        let count_scope = |s: BindingScope| BINDING_COMMANDS.iter().filter(|c| c.scope == s).count();
        assert_eq!(count_scope(BindingScope::Shot), 29);
        assert_eq!(count_scope(BindingScope::Collage), 6);
        assert_eq!(count_scope(BindingScope::Scroll), 6);
        assert_eq!(count_scope(BindingScope::Record), 6);
        assert_eq!(BINDING_COMMANDS.len(), 47);
    }

    #[test]
    fn parse_and_format_keyboard_and_mouse_bindings() {
        let p = ParsedBinding::parse("ctrl+shift+o").unwrap();
        assert_eq!(p.canonical, "Ctrl+Shift+O");
        assert!(p.ctrl && p.shift && !p.alt && !p.win);
        assert_eq!(p.vk, b'O' as u16);

        let m = ParsedBinding::parse("MouseX1").unwrap();
        assert!(m.is_mouse_button());
        assert_eq!(m.display_label(true), "鼠标侧键 1");
        assert_eq!(m.display_label(false), "Mouse X1");

        let empty = ParsedBinding::parse("").unwrap();
        assert!(!empty.is_bound());
        assert_eq!(empty.display_label(true), "—");
    }

    #[test]
    fn validate_detects_conflicts_and_reserved_keys() {
        let map = default_bindings_map();
        let rect_cmd = BINDING_COMMANDS.iter().find(|c| c.id == "rect").unwrap();
        let rec_cmd = BINDING_COMMANDS.iter().find(|c| c.id == "Record").unwrap();

        // 同作用域冲突：矩形不能抢占椭圆的 O
        let o_key = ParsedBinding::parse("O").unwrap();
        let err = validate_binding_assignment(rect_cmd, &o_key, &map, true).unwrap_err();
        assert!(err.contains("已占用") && err.contains("椭圆"), "err={err}");

        // 操作系统保留键 Win+E 被拦
        let win_e = ParsedBinding::parse("Win+E").unwrap();
        assert!(validate_binding_assignment(rect_cmd, &win_e, &map, true).is_err());

        // 截屏画布保留键（数字 1 / WASD / Delete）被拦
        let key_1 = ParsedBinding::parse("1").unwrap();
        assert!(validate_binding_assignment(rect_cmd, &key_1, &map, true).is_err());

        // 鼠标侧键在截屏作用域允许、在录屏作用域拦截
        let mx1 = ParsedBinding::parse("MouseX1").unwrap();
        assert!(validate_binding_assignment(rect_cmd, &mx1, &map, true).is_ok());
        assert!(validate_binding_assignment(rec_cmd, &mx1, &map, true).is_err());

        // 合法新组合键 F6 允许绑定
        let f6 = ParsedBinding::parse("F6").unwrap();
        assert!(validate_binding_assignment(rect_cmd, &f6, &map, true).is_ok());
    }

    #[test]
    fn binding_popup_state_machine_handles_listen_esc_unbind_and_pagination() {
        let work = RectI::new(0, 0, 1920, 1080);
        let anchor = RectI::new(800, 500, 1200, 540);
        let mut st = BindingPopupState::new(
            BindingScope::Shot,
            true,
            1.0,
            work,
            anchor,
            default_bindings_map(),
        );
        assert_eq!(st.columns, 2);
        assert_eq!(st.pages(), 2);
        let first_cmd = st.item_at_slot(0).unwrap();
        assert_eq!(first_cmd.id, "rect");

        // 进入录制态后按 Esc：仅取消录制，不关闭浮窗
        st.listening_cmd_id = Some("rect");
        assert_eq!(
            st.handle_key_event(VK_ESCAPE.0, false, false, false, false, |_, _| Ok(())),
            BindingKeyResult::Repaint
        );
        assert!(st.listening_cmd_id.is_none());

        // 非录制态按 Esc：仅关闭快捷键浮窗返回原截屏现场
        assert_eq!(
            st.handle_key_event(VK_ESCAPE.0, false, false, false, false, |_, _| Ok(())),
            BindingKeyResult::ClosePopup
        );

        // 录制态按 F7：合法保存并落盘回调
        let mut saved: Vec<(String, String)> = Vec::new();
        st.listening_cmd_id = Some("rect");
        assert_eq!(
            st.handle_key_event(VK_F1.0 + 6, false, false, false, false, |c, k| {
                saved.push((c.id.to_string(), k.to_string()));
                Ok(())
            }),
            BindingKeyResult::Repaint
        );
        assert_eq!(st.bindings.get("rect").map(String::as_str), Some("F7"));
        assert_eq!(saved, vec![("rect".to_string(), "F7".to_string())]);
        assert!(!st.status_is_error);

        // 录制态按 Backspace：解绑为空字符串
        st.listening_cmd_id = Some("rect");
        assert_eq!(
            st.handle_key_event(VK_BACK.0, false, false, false, false, |_, _| Ok(())),
            BindingKeyResult::Repaint
        );
        assert_eq!(st.bindings.get("rect").map(String::as_str), Some(""));

        // 切至录屏 Tab：行数自适应收缩，分页为 1
        st.select_scope(BindingScope::Record, 0);
        assert_eq!(st.pages(), 1);
        assert_eq!(st.list.len(), 6);
    }
}
