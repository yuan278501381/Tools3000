//! 远程协助主控增强策略引擎 (`RemoteMasterEngine`)。
//!
//! 核心不变量：
//! 1. 精准排除 WSLg 后台 RAIL/RDP 代理（如 `C:\Program Files\WSL\msrdc.exe`、`RAIL_WINDOW`、`RemoteApp`）；
//! 2. Raw Input / 自有低级键盘钩子类远控（Parsec/Moonlight/VMware/VirtualBox/GameViewer/UURemote）
//!    严禁截断钩子改发 `PostMessageW`，避免破坏其原生扫描码捕获引发 `Alt+Tab`/`Win` 死键；
//! 3. 修饰键卡死一键急救完整包含 8 组物理修饰键 (`LCtrl/RCtrl/LAlt/RAlt/LShift/RShift/LWin/RWin`) + 3 组鼠标键；
//! 4. 联合 `DWMWA_CLOAKED` 与虚拟桌面归属过滤隐藏/非当前虚拟桌面远控窗，杜绝跨桌面焦点穿透。

use serde::{Deserialize, Serialize};
use serde_json::Value;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardLayout, GetKeyboardLayoutList, HKL, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE,
    KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE,
    MAPVK_VK_TO_VSC, MOUSE_EVENT_FLAGS, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEUP,
    MOUSEEVENTF_RIGHTUP, MOUSEINPUT, MapVirtualKeyW, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GUITHREADINFO, GetAncestor, GetForegroundWindow, GetGUIThreadInfo,
    GetWindowThreadProcessId, IsWindow, PostMessageW, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN,
    WM_SYSKEYUP,
};

use crate::constants::{
    APP_MOD_MASK_ALT, APP_MOD_MASK_CTRL, APP_MOD_MASK_SHIFT, APP_MOD_MASK_WIN, VK_ADD, VK_BACK,
    VK_CONTROL, VK_DECIMAL, VK_DELETE, VK_DIVIDE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_F4,
    VK_HOME, VK_INSERT, VK_LCONTROL, VK_LEFT, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_MULTIPLY,
    VK_NEXT, VK_NUMPAD0, VK_PAUSE, VK_PRIOR, VK_RCONTROL, VK_RETURN, VK_RIGHT, VK_RMENU,
    VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_SNAPSHOT, VK_SPACE, VK_SUBTRACT, VK_TAB, VK_UP, WIN_MOD_ALT,
    WIN_MOD_CONTROL, WIN_MOD_SHIFT, WIN_MOD_WIN,
};
use crate::policy::{HotkeySafetyLevel, classify_hotkey_safety};
use crate::tsf_ime::{
    TsfInputProfile, activate_tsf_profile_win32, capture_active_tsf_profile_win32,
    query_ime_open_status_win32, query_per_window_input_method_win32,
};

/// 默认受管远程桌面客户端进程列表。
pub const DEFAULT_REMOTE_TARGET_PROCESSES: &[&str] = &[
    "ToDesk.exe",
    "SunloginClient.exe",
    "AnyDesk.exe",
    "RustDesk.exe",
    "mstsc.exe",
    "msrdc.exe",
    "msrdcw.exe",
    "TeamViewer.exe",
    "vncviewer.exe",
    "tv_w32.exe",
    "parsec.exe",
    "parsecd.exe",
    "Splashtop.exe",
    "UltraViewer_Desktop.exe",
    "vmware.exe",
    "vmware-vmx.exe",
    "vmware-remotemks.exe",
    "VirtualBoxVM.exe",
    "vmconnect.exe",
    "uuremote.exe",
    "GameViewer.exe",
    "Moonlight.exe",
];

/// 默认受管远程桌面客户端窗口类名列表。
pub const DEFAULT_REMOTE_TARGET_CLASSES: &[&str] = &[
    "TscShellContainerClass",
    "TSSHELLWND",
    "IHWindowClass",
    "OPContainerClass",
    "SunloginMain",
    "SunloginRemote",
    "ToDesk_Main",
    "ToDesk_Remote",
    "anydesk",
    "RustDesk",
    "TeamViewer",
];

/// 远程协助主控增强配置。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteMasterSettings {
    pub enabled: bool,
    pub hotkey_tunnel_enabled: bool,
    pub emergency_flush_enabled: bool,
    pub double_right_ctrl_trigger: bool,
    pub ime_sanitizer_enabled: bool,
    pub emergency_shortcut: String,
    pub target_processes: Vec<String>,
    pub target_classes: Vec<String>,
}

impl Default for RemoteMasterSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            hotkey_tunnel_enabled: true,
            emergency_flush_enabled: true,
            double_right_ctrl_trigger: false,
            ime_sanitizer_enabled: true,
            emergency_shortcut: "Ctrl+Alt+Backspace".to_string(),
            target_processes: DEFAULT_REMOTE_TARGET_PROCESSES
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            target_classes: DEFAULT_REMOTE_TARGET_CLASSES
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
        }
    }
}

impl RemoteMasterSettings {
    /// 从配置存储节点 (`/remote_boost`、历史 `/remote/targetClasses` 与 `/plugins/remote_boost/enabled`) 水合配置。
    /// 缺失键严格回退至 `RemoteMasterSettings::default()`（默认 `enabled == false`、完整 22 进程与 11 类名）。
    pub fn from_config_values(
        remote_boost: Option<&Value>,
        legacy_remote_classes: Option<&Value>,
        plugin_enabled: Option<bool>,
    ) -> Self {
        let mut s = Self::default();
        let mut has_explicit_classes = false;
        if let Some(obj) = remote_boost.and_then(Value::as_object) {
            if let Some(v) = obj.get("enabled").and_then(Value::as_bool) {
                s.enabled = v;
            }
            if let Some(v) = obj.get("hotkeyTunnelEnabled").and_then(Value::as_bool) {
                s.hotkey_tunnel_enabled = v;
            }
            if let Some(v) = obj.get("emergencyFlushEnabled").and_then(Value::as_bool) {
                s.emergency_flush_enabled = v;
            }
            if let Some(v) = obj.get("doubleRightCtrlTrigger").and_then(Value::as_bool) {
                s.double_right_ctrl_trigger = v;
            }
            if let Some(v) = obj.get("imeSanitizerEnabled").and_then(Value::as_bool) {
                s.ime_sanitizer_enabled = v;
            }
            if let Some(v) = obj.get("emergencyShortcut").and_then(Value::as_str) {
                s.emergency_shortcut = v.to_string();
            }
            if let Some(arr) = obj.get("targetProcesses").and_then(Value::as_array) {
                s.target_processes = arr
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|item| !item.is_empty())
                    .map(str::to_string)
                    .collect();
            }
            if let Some(arr) = obj.get("targetClasses").and_then(Value::as_array) {
                has_explicit_classes = true;
                s.target_classes = arr
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|item| !item.is_empty())
                    .map(str::to_string)
                    .collect();
            }
        }
        if !has_explicit_classes && let Some(arr) = legacy_remote_classes.and_then(Value::as_array) {
            s.target_classes = arr
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(str::to_string)
                .collect();
        }
        if let Some(en) = plugin_enabled {
            s.enabled = en;
        }
        s
    }
}

/// 已解析的专用急救快捷键。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ParsedEmergencyShortcut {
    pub valid: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    pub vk: u32,
}

/// 急救输入项描述（平台无关可测视图：8 修饰键 KEYUP + 3 鼠标键 UP）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmergencyFlushItem {
    KeyUp {
        vk: u16,
        scan_code: u16,
        extended: bool,
    },
    MouseUp {
        button: EmergencyMouseButton,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmergencyMouseButton {
    Left,
    Right,
    Middle,
}

/// 8 组修饰键硬件扫描码急救定义表。
pub const EMERGENCY_FLUSH_MODIFIERS: [(u16, u16, bool); 8] = [
    (VK_LCONTROL as u16, 0x1D, false),
    (VK_RCONTROL as u16, 0x1D, true),
    (VK_LMENU as u16, 0x38, false),
    (VK_RMENU as u16, 0x38, true),
    (VK_LSHIFT as u16, 0x2A, false),
    (VK_RSHIFT as u16, 0x36, false),
    (VK_LWIN as u16, 0x5B, true),
    (VK_RWIN as u16, 0x5C, true),
];

/// 前台远控窗判定上下文（纯数据输入，便于离线测试）。
#[derive(Debug, Clone, Default)]
pub struct RemoteWindowProbe<'a> {
    pub process_image_path: &'a str,
    pub class_name: &'a str,
    pub window_title: &'a str,
    pub visible: bool,
    pub iconic: bool,
    pub dwm_cloaked: u32,
    pub on_current_virtual_desktop: bool,
    pub width_px: i32,
    pub height_px: i32,
}

/// 远控窗分类结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteClientClassification {
    /// 非远控窗口，或被 WSLg / DWM Cloaked / 不可见 / 零面积排除。
    NotRemote,
    /// 标准消息队列远控客户端（可启用系统热键隧道改发）。
    StandardRemote,
    /// Raw Input / 自有低级键盘钩子远控客户端（挂起本机热键，但绝不截断钩子改发 `PostMessageW`）。
    RawInputRemote,
}

/// 判定指定进程名与类名是否匹配目标远程桌面客户端列表。
pub fn is_remote_process_or_class(
    process_name: &str,
    class_name: &str,
    target_processes: &[String],
    target_classes: &[String],
) -> bool {
    if process_name.is_empty() && class_name.is_empty() {
        return false;
    }
    let p_lower = process_name
        .rsplit_once(['\\', '/'])
        .map_or(process_name, |(_, f)| f)
        .to_ascii_lowercase();
    let c_lower = class_name.to_ascii_lowercase();

    for tp in target_processes {
        let trimmed = tp.trim();
        if trimmed.is_empty() {
            continue;
        }
        let tp_lower = trimmed.to_ascii_lowercase();
        if p_lower == tp_lower
            || (!tp_lower.contains('.') && p_lower == format!("{tp_lower}.exe"))
            || (!p_lower.contains('.') && format!("{p_lower}.exe") == tp_lower)
        {
            return true;
        }
    }

    for tc in target_classes {
        let trimmed = tc.trim();
        if trimmed.is_empty() {
            continue;
        }
        let tc_lower = trimmed.to_ascii_lowercase();
        if c_lower == tc_lower || c_lower.contains(&tc_lower) {
            return true;
        }
    }

    false
}

/// 判定是否属于 WSLg 后台 RAIL/RDP 代理（例如 `C:\Program Files\WSL\msrdc.exe`）。
/// WSLg 代理进程并非人工远程桌面主控会话，绝不得触发本机热键挂起或输入法强切。
pub fn is_wslg_proxy_process_or_window(
    process_image_path: &str,
    class_name: &str,
    window_title: &str,
) -> bool {
    if !class_name.is_empty() && class_name.eq_ignore_ascii_case("rail_window") {
        return true;
    }
    if !process_image_path.is_empty() {
        let full_lower = process_image_path.replace('/', "\\").to_ascii_lowercase();
        let file_name = full_lower
            .rsplit_once('\\')
            .map_or(full_lower.as_str(), |(_, f)| f);
        if file_name == "msrdc.exe" {
            if full_lower.contains("\\wsl\\")
                || full_lower.contains("windowssubsystemforlinux")
                || full_lower.contains("\\wslg\\")
            {
                return true;
            }
            if !window_title.is_empty() && window_title.eq_ignore_ascii_case("remoteapp") {
                return true;
            }
        }
    }
    false
}

/// 判定远控客户端是否采用底层 Raw Input / 自有低级键盘钩子捕获（Parsec / Moonlight / VMware / VirtualBox 等）。
/// 对此类客户端严禁拦截钩子链改发伪 `PostMessageW`。
pub fn is_raw_input_remote_client(process_name: &str, class_name: &str) -> bool {
    let p_lower = process_name
        .rsplit_once(['\\', '/'])
        .map_or(process_name, |(_, f)| f)
        .to_ascii_lowercase();

    const RAW_INPUT_PROCS: &[&str] = &[
        "parsec.exe",
        "parsecd.exe",
        "moonlight.exe",
        "vmware.exe",
        "vmware-vmx.exe",
        "vmware-remotemks.exe",
        "virtualboxvm.exe",
        "gameviewer.exe",
        "uuremote.exe",
        "parsec",
        "moonlight",
        "vmware",
        "virtualboxvm",
        "gameviewer",
        "uuremote",
    ];
    if RAW_INPUT_PROCS.contains(&p_lower.as_str()) {
        return true;
    }

    if !class_name.is_empty() {
        let c_lower = class_name.to_ascii_lowercase();
        if c_lower == "sdl_app" || c_lower.contains("mkswindow") {
            return true;
        }
    }
    false
}

/// 纯策略判定：给定 `DWMWA_CLOAKED` 与当前虚拟桌面归属状态，判定窗口是否被隐形或切离当前虚拟桌面。
#[inline]
pub const fn is_window_cloaked_or_off_current_desktop(
    dwm_cloaked: u32,
    on_current_virtual_desktop: bool,
) -> bool {
    dwm_cloaked != 0 || !on_current_virtual_desktop
}

/// 实机 Win32 `DwmGetWindowAttribute(DWMWA_CLOAKED)` 过滤探测。
pub fn is_hwnd_cloaked(hwnd: HWND) -> bool {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return true;
    }
    let query = |target: HWND| -> bool {
        let mut cloaked: u32 = 0;
        let hr = unsafe {
            DwmGetWindowAttribute(
                target,
                DWMWA_CLOAKED,
                &mut cloaked as *mut u32 as *mut core::ffi::c_void,
                std::mem::size_of::<u32>() as u32,
            )
        };
        hr.is_ok() && is_window_cloaked_or_off_current_desktop(cloaked, true)
    };
    if query(hwnd) {
        return true;
    }
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    !root.0.is_null() && root != hwnd && query(root)
}

/// 构建 11 项急救序列计划（8 修饰键 + 3 鼠标键，100% 离线可测）。
pub fn build_emergency_flush_plan() -> Vec<EmergencyFlushItem> {
    let mut plan = Vec::with_capacity(11);
    for (vk, scan_code, extended) in EMERGENCY_FLUSH_MODIFIERS {
        plan.push(EmergencyFlushItem::KeyUp {
            vk,
            scan_code,
            extended,
        });
    }
    plan.push(EmergencyFlushItem::MouseUp {
        button: EmergencyMouseButton::Left,
    });
    plan.push(EmergencyFlushItem::MouseUp {
        button: EmergencyMouseButton::Right,
    });
    plan.push(EmergencyFlushItem::MouseUp {
        button: EmergencyMouseButton::Middle,
    });
    plan
}

/// 构建 Win32 `SendInput` 原子化 11 项急救数组（8 组修饰键 KEYUP + 3 组鼠标键 UP）。
pub fn build_emergency_flush_inputs() -> Vec<INPUT> {
    let mut inputs = Vec::with_capacity(11);
    for item in build_emergency_flush_plan() {
        match item {
            EmergencyFlushItem::KeyUp {
                vk,
                scan_code,
                extended,
            } => {
                let mut flags = KEYEVENTF_KEYUP | KEYEVENTF_SCANCODE;
                if extended {
                    flags |= KEYEVENTF_EXTENDEDKEY;
                }
                inputs.push(INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: VIRTUAL_KEY(vk),
                            wScan: scan_code,
                            dwFlags: KEYBD_EVENT_FLAGS(flags.0),
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                });
            }
            EmergencyFlushItem::MouseUp { button } => {
                let flag = match button {
                    EmergencyMouseButton::Left => MOUSEEVENTF_LEFTUP,
                    EmergencyMouseButton::Right => MOUSEEVENTF_RIGHTUP,
                    EmergencyMouseButton::Middle => MOUSEEVENTF_MIDDLEUP,
                };
                inputs.push(INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dx: 0,
                            dy: 0,
                            mouseData: 0,
                            dwFlags: MOUSE_EVENT_FLAGS(flag.0),
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                });
            }
        }
    }
    inputs
}

/// 解析专用急救快捷键（严禁裸单键、纯 Shift+字母/数字/空格及系统级 `HardBlocked` 键）。
pub fn parse_emergency_shortcut(raw: &str) -> ParsedEmergencyShortcut {
    let mut res = ParsedEmergencyShortcut::default();
    if raw.trim().is_empty() {
        return res;
    }

    let tokens: Vec<String> = raw
        .split('+')
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    if tokens.is_empty() {
        return res;
    }

    for tok in &tokens[..tokens.len() - 1] {
        match tok.as_str() {
            "ctrl" | "control" => res.ctrl = true,
            "alt" => res.alt = true,
            "shift" => res.shift = true,
            "win" | "meta" => res.win = true,
            _ => return ParsedEmergencyShortcut::default(),
        }
    }

    let key_tok = &tokens[tokens.len() - 1];
    let vk = if let Some(rest) = key_tok.strip_prefix('f')
        && !rest.is_empty()
        && let Ok(n) = rest.parse::<u32>()
        && (1..=24).contains(&n)
    {
        Some(VK_F1 + n - 1)
    } else {
        match key_tok.as_str() {
            "backspace" | "back" => Some(VK_BACK),
            "delete" | "del" => Some(VK_DELETE),
            "escape" | "esc" => Some(VK_ESCAPE),
            "space" => Some(VK_SPACE),
            "tab" => Some(VK_TAB),
            "return" | "enter" | "numenter" => Some(VK_RETURN),
            "home" => Some(VK_HOME),
            "end" => Some(VK_END),
            "pageup" | "pgup" => Some(VK_PRIOR),
            "pagedown" | "pgdn" => Some(VK_NEXT),
            "insert" | "ins" => Some(VK_INSERT),
            "pause" | "break" => Some(VK_PAUSE),
            "printscreen" => Some(VK_SNAPSHOT),
            "up" => Some(VK_UP),
            "down" => Some(VK_DOWN),
            "left" => Some(VK_LEFT),
            "right" => Some(VK_RIGHT),
            "num0" | "numpad0" => Some(VK_NUMPAD0),
            "num1" | "numpad1" => Some(VK_NUMPAD0 + 1),
            "num2" | "numpad2" => Some(VK_NUMPAD0 + 2),
            "num3" | "numpad3" => Some(VK_NUMPAD0 + 3),
            "num4" | "numpad4" => Some(VK_NUMPAD0 + 4),
            "num5" | "numpad5" => Some(VK_NUMPAD0 + 5),
            "num6" | "numpad6" => Some(VK_NUMPAD0 + 6),
            "num7" | "numpad7" => Some(VK_NUMPAD0 + 7),
            "num8" | "numpad8" => Some(VK_NUMPAD0 + 8),
            "num9" | "numpad9" => Some(VK_NUMPAD0 + 9),
            "numadd" => Some(VK_ADD),
            "num-" | "numsubtract" => Some(VK_SUBTRACT),
            "num*" | "nummultiply" => Some(VK_MULTIPLY),
            "num/" | "numdivide" => Some(VK_DIVIDE),
            "num." | "numdecimal" => Some(VK_DECIMAL),
            _ if key_tok.len() == 1 && key_tok.as_bytes()[0].is_ascii_alphanumeric() => {
                Some(u32::from(key_tok.as_bytes()[0].to_ascii_uppercase()))
            }
            _ => key_tok
                .strip_prefix("0x")
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .filter(|&v| v > 0 && v <= 0xFF),
        }
    };

    let Some(vk) = vk else {
        return ParsedEmergencyShortcut::default();
    };
    if !(res.ctrl || res.alt || res.shift || res.win) {
        return ParsedEmergencyShortcut::default();
    }
    if res.shift && !res.ctrl && !res.alt && !res.win {
        let is_letter = (b'A' as u32..=b'Z' as u32).contains(&vk);
        let is_digit = (b'0' as u32..=b'9' as u32).contains(&vk);
        if is_letter || is_digit || vk == VK_SPACE {
            return ParsedEmergencyShortcut::default();
        }
    }

    let mut mods = 0u32;
    if res.ctrl {
        mods |= WIN_MOD_CONTROL;
    }
    if res.alt {
        mods |= WIN_MOD_ALT;
    }
    if res.shift {
        mods |= WIN_MOD_SHIFT;
    }
    if res.win {
        mods |= WIN_MOD_WIN;
    }
    if classify_hotkey_safety(mods, vk, false) == HotkeySafetyLevel::HardBlocked {
        return ParsedEmergencyShortcut::default();
    }

    res.vk = vk;
    res.valid = true;
    res
}

/// 构建 Win32 键盘消息的 `LPARAM` 参数（扫描码、扩展键、Alt 状态与前后转换位）。
pub const fn make_key_lparam(
    scan_code: u32,
    is_extended: bool,
    is_key_up: bool,
    is_alt_down: bool,
    is_repeat: bool,
) -> isize {
    let mut lp: u64 = 1; // repeat count = 1
    lp |= ((scan_code & 0xFF) as u64) << 16;
    if is_extended {
        lp |= 1u64 << 24;
    }
    if is_alt_down {
        lp |= 1u64 << 29;
    }
    if is_repeat {
        lp |= 1u64 << 30;
    }
    if is_key_up {
        lp |= 1u64 << 30;
        lp |= 1u64 << 31;
    }
    lp as isize
}

/// 远控切窗输入法净化与还原抽象后端（支持 Win32/TSF 实机与 100% 离线确定性单元测试）。
pub trait ImeLayoutBackend: Send + Sync {
    /// 读取指定窗口线程当前激活的键盘布局句柄 (`HKL as isize`)。
    fn current_hkl_for_hwnd(&self, hwnd: usize) -> isize;
    /// 查找系统已安装的纯英文 (`0x0409` 优先) 键盘布局句柄；未安装时返回 `0`。
    fn find_english_hkl(&self) -> isize;
    /// 非阻塞投递切换键盘布局 (`WM_INPUTLANGCHANGEREQUEST`)。
    fn post_switch_layout(&self, hwnd: usize, hkl: isize);
    /// 非阻塞开启/关闭目标窗默认 IME 中文转换状态 (`WM_IME_CONTROL / IMC_SETOPENSTATUS`)。
    fn post_ime_open_status(&self, hwnd: usize, open: bool);
    /// 读取当前实际前台窗口句柄。
    fn current_foreground_hwnd(&self) -> usize;
    /// 系统是否启用「允许我为每个应用窗口使用不同的输入法」(`SPI_GETTHREADLOCALINPUTSETTINGS`)。
    fn is_per_window_input_method(&self) -> bool {
        false
    }
    /// 非阻塞有界查询目标窗口当前 IME 中文组字态是否打开（`IMC_GETOPENSTATUS`）。
    fn query_ime_open_status(&self, _hwnd: usize) -> Option<bool> {
        None
    }
    /// 读取当前活跃的 Windows TSF 输入法配置文件（精确区分共享 `0x0804` HKL 的搜狗/微软/微信/小狼毫等 TIP）。
    fn capture_active_tsf_profile(&self) -> Option<TsfInputProfile> {
        None
    }
    /// 通过 TSF `ITfInputProcessorProfileMgr::ActivateProfile` 精准还原第三方输入法（严禁裸发 `0x0804` HKL 踢飞搜狗）。
    fn activate_tsf_profile(&self, _profile: &TsfInputProfile) -> bool {
        false
    }
}

/// 生产级 Win32 输入法布局控制器（0 阻塞 `PostMessageW`，绝不强行 `LoadKeyboardLayoutW` 污染语言栏）。
#[derive(Debug, Default, Clone, Copy)]
pub struct Win32ImeLayoutBackend;

#[cfg(windows)]
#[link(name = "imm32")]
unsafe extern "system" {
    fn ImmGetDefaultIMEWnd(hwnd: HWND) -> HWND;
}

const WM_INPUTLANGCHANGEREQUEST_MSG: u32 = 0x0050;
const WM_IME_CONTROL_MSG: u32 = 0x0283;
const IMC_SETOPENSTATUS_CMD: usize = 0x0006;

impl ImeLayoutBackend for Win32ImeLayoutBackend {
    fn current_hkl_for_hwnd(&self, hwnd: usize) -> isize {
        let h = HWND(hwnd as *mut core::ffi::c_void);
        let tid = if !h.0.is_null() {
            unsafe { GetWindowThreadProcessId(h, None) }
        } else {
            0
        };
        let mut hkl = unsafe { GetKeyboardLayout(tid) };
        if hkl.0.is_null() {
            hkl = unsafe { GetKeyboardLayout(0) };
        }
        hkl.0 as isize
    }

    fn find_english_hkl(&self) -> isize {
        let count = unsafe { GetKeyboardLayoutList(None) };
        if count <= 0 {
            return 0;
        }
        let mut list = vec![HKL::default(); count as usize];
        let fetched = unsafe { GetKeyboardLayoutList(Some(&mut list)) };
        if fetched <= 0 {
            return 0;
        }
        let mut fallback = 0isize;
        for hkl in &list[..fetched as usize] {
            let lang_id = (hkl.0 as usize) & 0xFFFF;
            if lang_id == 0x0409 {
                return hkl.0 as isize;
            }
            if fallback == 0 && (lang_id & 0x03FF) == 0x09 {
                fallback = hkl.0 as isize;
            }
        }
        fallback
    }

    fn post_switch_layout(&self, hwnd: usize, hkl: isize) {
        if hwnd == 0 || hkl == 0 {
            return;
        }
        let h = HWND(hwnd as *mut core::ffi::c_void);
        if unsafe { IsWindow(Some(h)).as_bool() } {
            unsafe {
                let _ = PostMessageW(
                    Some(h),
                    WM_INPUTLANGCHANGEREQUEST_MSG,
                    WPARAM(0),
                    LPARAM(hkl),
                );
            }
        }
    }

    fn post_ime_open_status(&self, hwnd: usize, open: bool) {
        if hwnd == 0 {
            return;
        }
        let h = HWND(hwnd as *mut core::ffi::c_void);
        if !unsafe { IsWindow(Some(h)).as_bool() } {
            return;
        }
        #[cfg(windows)]
        {
            let ime_wnd = unsafe { ImmGetDefaultIMEWnd(h) };
            if !ime_wnd.0.is_null() && unsafe { IsWindow(Some(ime_wnd)).as_bool() } {
                unsafe {
                    let _ = PostMessageW(
                        Some(ime_wnd),
                        WM_IME_CONTROL_MSG,
                        WPARAM(IMC_SETOPENSTATUS_CMD),
                        LPARAM(isize::from(open)),
                    );
                }
            }
        }
    }

    fn current_foreground_hwnd(&self) -> usize {
        unsafe { GetForegroundWindow().0 as usize }
    }

    fn is_per_window_input_method(&self) -> bool {
        query_per_window_input_method_win32()
    }

    fn query_ime_open_status(&self, hwnd: usize) -> Option<bool> {
        query_ime_open_status_win32(hwnd)
    }

    fn capture_active_tsf_profile(&self) -> Option<TsfInputProfile> {
        capture_active_tsf_profile_win32()
    }

    fn activate_tsf_profile(&self, profile: &TsfInputProfile) -> bool {
        activate_tsf_profile_win32(profile)
    }
}

/// 锁外执行的远控 IME 净化/还原工作项（确保 `RemoteMasterEngine` 互斥锁内 0 跨进程调用、0 COM 激活）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteImeWork {
    None,
    EnterOrSwitch {
        remote_hwnd: usize,
        first_entry: bool,
        prev_local_hwnd: usize,
    },
    Exit {
        prev_remote_hwnd: usize,
        was_per_window: bool,
        saved_open: Option<bool>,
        saved_profile: Option<TsfInputProfile>,
    },
}

/// 首次进入远控前从本地前台窗口捕获的只读输入法快照（仅在全局共享模式下用于离场无损还原）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RemoteImeCapturedSnapshot {
    pub per_window_mode: bool,
    pub saved_hkl: isize,
    pub saved_open: Option<bool>,
    pub saved_profile: Option<TsfInputProfile>,
}

#[inline]
fn is_english_hkl(hkl: isize) -> bool {
    hkl != 0 && (((hkl as usize) & 0x03FF) == 0x09)
}

/// 在不持有任何业务锁的上下文中执行远控 IME 净化或离场还原：
/// 1. 进入远控：默认 100% 零布局切换，仅向远控窗口投递 `IMC_SETOPENSTATUS(false)` 关闭中文组字态，
///    0 概率破坏键盘布局列表或把搜狗拼音踢成微软拼音；
/// 2. 每窗独立模式 (`SPI_GETTHREADLOCALINPUTSETTINGS == true`)：离开远控时绝不向新本地前台窗投递任何输入法变更；
/// 3. 全局共享模式 (`per_window == false`)：离开远控时若 TSF Profile 发生漂移则通过 `ActivateProfile` 精准恢复原搜狗/微信/小狼毫 TIP，
///    并仅当进入前明确开启了中文组字态 (`Some(true)`) 时恢复 `IMC_SETOPENSTATUS(true)`。
pub fn execute_remote_ime_work(
    work: RemoteImeWork,
    ime: &dyn ImeLayoutBackend,
) -> Option<RemoteImeCapturedSnapshot> {
    match work {
        RemoteImeWork::None => None,
        RemoteImeWork::EnterOrSwitch {
            remote_hwnd,
            first_entry,
            prev_local_hwnd,
        } => {
            let captured = if first_entry {
                let per_window_mode = ime.is_per_window_input_method();
                if per_window_mode {
                    Some(RemoteImeCapturedSnapshot {
                        per_window_mode: true,
                        saved_hkl: 0,
                        saved_open: None,
                        saved_profile: None,
                    })
                } else {
                    let probe_hwnd = if prev_local_hwnd != 0 && prev_local_hwnd != remote_hwnd {
                        prev_local_hwnd
                    } else {
                        0
                    };
                    let raw_hkl = if probe_hwnd != 0 {
                        ime.current_hkl_for_hwnd(probe_hwnd)
                    } else {
                        0
                    };
                    let saved_hkl = if is_english_hkl(raw_hkl) { 0 } else { raw_hkl };
                    let saved_open = if probe_hwnd != 0 {
                        ime.query_ime_open_status(probe_hwnd)
                    } else {
                        None
                    };
                    let saved_profile = ime
                        .capture_active_tsf_profile()
                        .filter(TsfInputProfile::is_non_english_tip);
                    Some(RemoteImeCapturedSnapshot {
                        per_window_mode: false,
                        saved_hkl,
                        saved_open,
                        saved_profile,
                    })
                }
            } else {
                None
            };
            if remote_hwnd != 0 {
                // 零布局切换净化：仅关闭远控窗的中文组字态为英文半角，绝不强发 WM_INPUTLANGCHANGEREQUEST 破坏 TSF TIP
                ime.post_ime_open_status(remote_hwnd, false);
            }
            captured
        }
        RemoteImeWork::Exit {
            prev_remote_hwnd,
            was_per_window,
            saved_open,
            saved_profile,
        } => {
            if was_per_window {
                // 每窗独立输入法下，Windows 已原生保存每个本地应用的独立输入法状态，离开远控严禁污染 cur_fg！
                return None;
            }
            let cur_fg = ime.current_foreground_hwnd();
            if let Some(profile) = saved_profile {
                let current_profile = ime.capture_active_tsf_profile();
                if current_profile.as_ref() != Some(&profile) {
                    let _ = ime.activate_tsf_profile(&profile);
                }
            }
            if saved_open == Some(true) && cur_fg != 0 && cur_fg != prev_remote_hwnd {
                ime.post_ime_open_status(cur_fg, true);
            }
            None
        }
    }
}

/// 前台远控窗状态跃迁描述。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteForegroundTransition {
    pub is_remote: bool,
    pub prev_is_remote: bool,
    pub gained_or_switched_hwnd: Option<usize>,
    pub lost_prev_hwnd: Option<usize>,
    pub was_raw_input: bool,
    pub classification: RemoteClientClassification,
    pub active_process: String,
}

/// 低级键盘钩子传入 `RemoteMasterEngine` 的纯上下文数据。
#[derive(Debug, Clone, Copy, Default)]
pub struct RemoteKeyEvalContext {
    pub vk_code: u32,
    pub scan_code: u32,
    pub is_key_up: bool,
    pub is_injected: bool,
    pub ll_flags: u32,
    pub live_logical_mod_mask: u8,
    pub now_tick_ms: u64,
    pub bypass_injected_for_test: bool,
}

/// `RemoteMasterEngine` 对低级键盘事件的决策动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteTunnelKeyAction {
    PassThrough,
    ConsumeAndEmergencyFlush,
    TunnelPostToForeground {
        msg: u32,
        vk: u32,
        scan_code: u32,
        is_extended: bool,
        is_key_up: bool,
        is_alt_down: bool,
    },
    PassThroughAndReleaseRemoteWin,
}

/// 向受管远控目标窗口（优先 `GetGUIThreadInfo.hwndFocus` 画布）非阻塞投递键盘消息。
pub fn post_key_to_remote_target(
    fg_hwnd: usize,
    msg: u32,
    vk: u32,
    scan_code: u32,
    is_extended: bool,
    is_key_up: bool,
    is_alt_down: bool,
) {
    if fg_hwnd == 0 {
        return;
    }
    let fg = HWND(fg_hwnd as *mut core::ffi::c_void);
    if !unsafe { IsWindow(Some(fg)).as_bool() } {
        return;
    }
    let mut target = fg;
    let tid = unsafe { GetWindowThreadProcessId(fg, None) };
    if tid != 0 {
        let mut gti = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetGUIThreadInfo(tid, &mut gti) }.is_ok()
            && !gti.hwndFocus.0.is_null()
            && unsafe { IsWindow(Some(gti.hwndFocus)).as_bool() }
        {
            target = gti.hwndFocus;
        }
    }
    let sc = if scan_code != 0 {
        scan_code
    } else {
        unsafe { MapVirtualKeyW(vk, MAPVK_VK_TO_VSC) }
    };
    let lp = make_key_lparam(sc, is_extended, is_key_up, is_alt_down, false);
    unsafe {
        let _ = PostMessageW(Some(target), msg, WPARAM(vk as usize), LPARAM(lp));
    }
}

/// 远控策略状态机引擎（可完全离线确定性测试）。
#[derive(Debug, Clone)]
pub struct RemoteMasterEngine {
    settings: RemoteMasterSettings,
    parsed_emergency: ParsedEmergencyShortcut,
    active_classification: RemoteClientClassification,
    active_hwnd: usize,
    last_remote_hwnd: usize,
    last_local_hwnd: usize,
    active_process: String,
    ime_sanitized: bool,
    ime_sanitized_per_window: bool,
    saved_hkl: isize,
    saved_local_ime_open: Option<bool>,
    saved_local_tsf_profile: Option<TsfInputProfile>,
    ime_closed_via_control: bool,
    win_key_down: bool,
    last_right_ctrl_up_ms: u64,
    other_key_pressed_since_right_ctrl: bool,
}

impl Default for RemoteMasterEngine {
    fn default() -> Self {
        Self::new(RemoteMasterSettings::default())
    }
}

impl RemoteMasterEngine {
    pub fn new(settings: RemoteMasterSettings) -> Self {
        let parsed_emergency = parse_emergency_shortcut(&settings.emergency_shortcut);
        Self {
            settings,
            parsed_emergency,
            active_classification: RemoteClientClassification::NotRemote,
            active_hwnd: 0,
            last_remote_hwnd: 0,
            last_local_hwnd: 0,
            active_process: String::new(),
            ime_sanitized: false,
            ime_sanitized_per_window: false,
            saved_hkl: 0,
            saved_local_ime_open: None,
            saved_local_tsf_profile: None,
            ime_closed_via_control: false,
            win_key_down: false,
            last_right_ctrl_up_ms: 0,
            other_key_pressed_since_right_ctrl: false,
        }
    }

    pub fn settings(&self) -> &RemoteMasterSettings {
        &self.settings
    }

    pub fn update_settings(&mut self, settings: RemoteMasterSettings) {
        self.parsed_emergency = parse_emergency_shortcut(&settings.emergency_shortcut);
        if !settings.enabled {
            self.active_classification = RemoteClientClassification::NotRemote;
            self.active_hwnd = 0;
            self.active_process.clear();
            self.win_key_down = false;
            self.last_right_ctrl_up_ms = 0;
            self.other_key_pressed_since_right_ctrl = false;
        }
        self.settings = settings;
    }

    pub fn parsed_emergency_shortcut(&self) -> ParsedEmergencyShortcut {
        self.parsed_emergency
    }

    #[inline]
    pub fn active_classification(&self) -> RemoteClientClassification {
        self.active_classification
    }

    #[inline]
    pub fn active_hwnd(&self) -> usize {
        self.active_hwnd
    }

    #[inline]
    pub fn last_remote_hwnd(&self) -> usize {
        self.last_remote_hwnd
    }

    #[inline]
    pub fn active_process(&self) -> &str {
        &self.active_process
    }

    #[inline]
    pub fn is_ime_sanitized(&self) -> bool {
        self.ime_sanitized
    }

    #[inline]
    pub fn saved_hkl(&self) -> isize {
        self.saved_hkl
    }

    #[inline]
    pub fn reset_transient_key_state(&mut self) {
        self.win_key_down = false;
        self.last_right_ctrl_up_ms = 0;
        self.other_key_pressed_since_right_ctrl = false;
    }

    /// 评估前台窗口是否属于受管远控客户端，并严格执行 WSLg 排除、`DWMWA_CLOAKED` 过滤与 RawInput 分级。
    pub fn classify_window(&self, probe: &RemoteWindowProbe<'_>) -> RemoteClientClassification {
        if !self.settings.enabled {
            return RemoteClientClassification::NotRemote;
        }
        if !probe.visible
            || probe.iconic
            || is_window_cloaked_or_off_current_desktop(
                probe.dwm_cloaked,
                probe.on_current_virtual_desktop,
            )
            || probe.width_px <= 1
            || probe.height_px <= 1
        {
            return RemoteClientClassification::NotRemote;
        }

        if is_wslg_proxy_process_or_window(
            probe.process_image_path,
            probe.class_name,
            probe.window_title,
        ) {
            return RemoteClientClassification::NotRemote;
        }

        if !is_remote_process_or_class(
            probe.process_image_path,
            probe.class_name,
            &self.settings.target_processes,
            &self.settings.target_classes,
        ) {
            return RemoteClientClassification::NotRemote;
        }

        if is_raw_input_remote_client(probe.process_image_path, probe.class_name) {
            RemoteClientClassification::RawInputRemote
        } else {
            RemoteClientClassification::StandardRemote
        }
    }

    /// 更新当前前台窗口探测结果并返回是否应挂起本机全局热键（兼容无句柄简易测试接口）。
    pub fn on_foreground_changed(&mut self, probe: &RemoteWindowProbe<'_>) -> bool {
        self.on_foreground_changed_with_hwnd(1, probe).is_remote
    }

    /// 完整跟踪前台远控窗口句柄与切窗 `A -> B` / 离场状态跃迁。
    pub fn on_foreground_changed_with_hwnd(
        &mut self,
        hwnd: usize,
        probe: &RemoteWindowProbe<'_>,
    ) -> RemoteForegroundTransition {
        let prev_is_remote = self.is_remote_foreground();
        let prev_hwnd = self.active_hwnd;
        let was_raw_input = self.active_classification == RemoteClientClassification::RawInputRemote;

        let next_class = self.classify_window(probe);
        let next_is_remote = next_class != RemoteClientClassification::NotRemote;
        self.active_classification = next_class;

        if next_is_remote {
            let proc_base = probe
                .process_image_path
                .rsplit_once(['\\', '/'])
                .map_or(probe.process_image_path, |(_, f)| f)
                .trim();
            self.active_process = if !proc_base.is_empty() {
                proc_base.to_string()
            } else {
                probe.class_name.trim().to_string()
            };
            self.active_hwnd = hwnd;
            if hwnd != 0 {
                self.last_remote_hwnd = hwnd;
            }
            let switched = !prev_is_remote || prev_hwnd != hwnd;
            if switched {
                self.reset_transient_key_state();
            }
            RemoteForegroundTransition {
                is_remote: true,
                prev_is_remote,
                gained_or_switched_hwnd: switched.then_some(hwnd),
                lost_prev_hwnd: None,
                was_raw_input,
                classification: next_class,
                active_process: self.active_process.clone(),
            }
        } else {
            self.active_hwnd = 0;
            self.active_process.clear();
            if hwnd != 0 {
                self.last_local_hwnd = hwnd;
            }
            let lost = prev_is_remote || prev_hwnd != 0 || self.ime_sanitized;
            if lost {
                self.reset_transient_key_state();
            }
            RemoteForegroundTransition {
                is_remote: false,
                prev_is_remote,
                gained_or_switched_hwnd: None,
                lost_prev_hwnd: lost.then_some(prev_hwnd),
                was_raw_input,
                classification: RemoteClientClassification::NotRemote,
                active_process: String::new(),
            }
        }
    }

    /// 锁内纯状态规划：生成待执行的 IME 净化/还原动作（零跨进程消息、零 COM 调用）。
    pub fn begin_ime_transition(&mut self, tr: &RemoteForegroundTransition) -> RemoteImeWork {
        if let Some(hwnd) = tr.gained_or_switched_hwnd {
            if !self.settings.ime_sanitizer_enabled {
                return RemoteImeWork::None;
            }
            let first_entry = !self.ime_sanitized;
            let prev_local_hwnd = self.last_local_hwnd;
            self.ime_sanitized = true;
            self.ime_closed_via_control = true;
            RemoteImeWork::EnterOrSwitch {
                remote_hwnd: hwnd,
                first_entry,
                prev_local_hwnd,
            }
        } else if let Some(prev_hwnd) = tr.lost_prev_hwnd {
            if !self.ime_sanitized {
                return RemoteImeWork::None;
            }
            let was_per_window = self.ime_sanitized_per_window;
            let saved_open = self.saved_local_ime_open.take();
            let saved_profile = self.saved_local_tsf_profile.take();
            self.saved_hkl = 0;
            self.ime_sanitized_per_window = false;
            self.ime_closed_via_control = false;
            self.ime_sanitized = false;
            RemoteImeWork::Exit {
                prev_remote_hwnd: prev_hwnd,
                was_per_window,
                saved_open,
                saved_profile,
            }
        } else {
            RemoteImeWork::None
        }
    }

    /// 锁内极速回写首次进入远控前捕获的本地输入法只读快照。
    pub fn commit_ime_captured_snapshot(&mut self, snap: RemoteImeCapturedSnapshot) {
        if !self.ime_sanitized {
            return;
        }
        self.ime_sanitized_per_window = snap.per_window_mode;
        self.saved_hkl = snap.saved_hkl;
        self.saved_local_ime_open = snap.saved_open;
        self.saved_local_tsf_profile = snap.saved_profile;
    }

    /// 按跃迁结果执行无损零布局切换远控 IME 净化（含 `A -> B` 切窗重投）与离开 TSF 精准还原。
    pub fn apply_transition_ime(
        &mut self,
        tr: &RemoteForegroundTransition,
        ime: &dyn ImeLayoutBackend,
    ) {
        let work = self.begin_ime_transition(tr);
        if let Some(snap) = execute_remote_ime_work(work, ime) {
            self.commit_ime_captured_snapshot(snap);
        }
    }

    /// 评估远控前台下的低级键盘事件（右 Ctrl 急救 / 急救快捷键 / 非全屏隧道 `PostMessageW`）。
    pub fn evaluate_low_level_key(&mut self, ctx: &RemoteKeyEvalContext) -> RemoteTunnelKeyAction {
        if !self.settings.enabled || !self.is_remote_foreground() {
            self.last_right_ctrl_up_ms = 0;
            self.win_key_down = false;
            return RemoteTunnelKeyAction::PassThrough;
        }

        let vk = ctx.vk_code;
        let is_up = ctx.is_key_up;
        let is_down = !is_up;

        // 1. 远程修饰键卡死急救触发器（双击右 Ctrl 400ms 窗 + 专用急救快捷键）
        if self.settings.emergency_flush_enabled {
            if self.settings.double_right_ctrl_trigger {
                let is_right_ctrl =
                    vk == VK_RCONTROL || (vk == VK_CONTROL && (ctx.ll_flags & 0x01) != 0);
                if is_right_ctrl {
                    if is_up {
                        let last = self.last_right_ctrl_up_ms;
                        if last > 0
                            && ctx.now_tick_ms >= last
                            && ctx.now_tick_ms.saturating_sub(last) <= 400
                            && !self.other_key_pressed_since_right_ctrl
                        {
                            self.last_right_ctrl_up_ms = 0;
                            self.other_key_pressed_since_right_ctrl = false;
                            self.win_key_down = false;
                            return RemoteTunnelKeyAction::ConsumeAndEmergencyFlush;
                        }
                        self.last_right_ctrl_up_ms = ctx.now_tick_ms;
                        self.other_key_pressed_since_right_ctrl = false;
                    }
                } else if is_down {
                    self.other_key_pressed_since_right_ctrl = true;
                }
            }

            if self.parsed_emergency.valid && is_down && vk == self.parsed_emergency.vk {
                let has_ctrl = (ctx.live_logical_mod_mask & APP_MOD_MASK_CTRL) != 0
                    || matches!(vk, VK_CONTROL | VK_LCONTROL | VK_RCONTROL);
                let has_alt = (ctx.live_logical_mod_mask & APP_MOD_MASK_ALT) != 0
                    || (ctx.ll_flags & 0x20) != 0
                    || matches!(vk, VK_MENU | VK_LMENU | VK_RMENU);
                let has_shift = (ctx.live_logical_mod_mask & APP_MOD_MASK_SHIFT) != 0
                    || matches!(vk, VK_SHIFT | VK_LSHIFT | VK_RSHIFT);
                let has_win = (ctx.live_logical_mod_mask & APP_MOD_MASK_WIN) != 0
                    || self.win_key_down
                    || matches!(vk, VK_LWIN | VK_RWIN);
                if has_ctrl == self.parsed_emergency.ctrl
                    && has_alt == self.parsed_emergency.alt
                    && has_shift == self.parsed_emergency.shift
                    && has_win == self.parsed_emergency.win
                {
                    self.reset_transient_key_state();
                    return RemoteTunnelKeyAction::ConsumeAndEmergencyFlush;
                }
            }
        }

        // 2. 沉浸式系统热键隧道转发（仅 StandardRemote；RawInput 客户端绝不截钩改发）
        if !self.should_tunnel_system_hotkeys_via_post_message() {
            self.win_key_down = false;
            return RemoteTunnelKeyAction::PassThrough;
        }
        if !ctx.bypass_injected_for_test && ctx.is_injected {
            return RemoteTunnelKeyAction::PassThrough;
        }

        // 2a. 单独 Win 键按下与松开
        if vk == VK_LWIN || vk == VK_RWIN {
            if is_down {
                self.win_key_down = true;
                return RemoteTunnelKeyAction::TunnelPostToForeground {
                    msg: WM_KEYDOWN,
                    vk,
                    scan_code: ctx.scan_code,
                    is_extended: true,
                    is_key_up: false,
                    is_alt_down: false,
                };
            }
            self.win_key_down = false;
            return RemoteTunnelKeyAction::TunnelPostToForeground {
                msg: WM_KEYUP,
                vk,
                scan_code: ctx.scan_code,
                is_extended: true,
                is_key_up: true,
                is_alt_down: false,
            };
        }

        // 2b. Win 键按住期间的组合键（Win+Ctrl+Left/Right/D/F4 放行本地虚拟桌面切换）
        let phys_win = (ctx.live_logical_mod_mask & APP_MOD_MASK_WIN) != 0;
        if !ctx.bypass_injected_for_test && self.win_key_down && !phys_win {
            self.win_key_down = false;
        }
        let has_win = self.win_key_down || phys_win;
        if has_win {
            if (ctx.live_logical_mod_mask & APP_MOD_MASK_CTRL) != 0
                && matches!(vk, x if x == VK_LEFT || x == VK_RIGHT || x == VK_F4 || x == b'D' as u32)
            {
                let had_win = std::mem::take(&mut self.win_key_down);
                return if had_win {
                    RemoteTunnelKeyAction::PassThroughAndReleaseRemoteWin
                } else {
                    RemoteTunnelKeyAction::PassThrough
                };
            }
            return RemoteTunnelKeyAction::TunnelPostToForeground {
                msg: if is_up { WM_KEYUP } else { WM_KEYDOWN },
                vk,
                scan_code: ctx.scan_code,
                is_extended: (ctx.ll_flags & 0x01) != 0,
                is_key_up: is_up,
                is_alt_down: false,
            };
        }

        // 2c. Alt+Tab 直通远端
        if vk == VK_TAB {
            let has_alt = (ctx.live_logical_mod_mask & APP_MOD_MASK_ALT) != 0
                || (ctx.ll_flags & 0x20) != 0;
            if has_alt {
                return RemoteTunnelKeyAction::TunnelPostToForeground {
                    msg: if is_up { WM_SYSKEYUP } else { WM_SYSKEYDOWN },
                    vk: VK_TAB,
                    scan_code: ctx.scan_code,
                    is_extended: false,
                    is_key_up: is_up,
                    is_alt_down: true,
                };
            }
        }

        // 2d. Ctrl+Shift+Esc / Ctrl+Esc 直通远端
        if vk == VK_ESCAPE {
            let has_ctrl = (ctx.live_logical_mod_mask & APP_MOD_MASK_CTRL) != 0;
            let has_shift = (ctx.live_logical_mod_mask & APP_MOD_MASK_SHIFT) != 0;
            let has_alt = (ctx.live_logical_mod_mask & APP_MOD_MASK_ALT) != 0
                || (ctx.ll_flags & 0x20) != 0;
            if (has_ctrl && has_shift) || (has_ctrl && !has_shift && !has_alt) {
                return RemoteTunnelKeyAction::TunnelPostToForeground {
                    msg: if is_up { WM_KEYUP } else { WM_KEYDOWN },
                    vk: VK_ESCAPE,
                    scan_code: ctx.scan_code,
                    is_extended: false,
                    is_key_up: is_up,
                    is_alt_down: false,
                };
            }
        }

        RemoteTunnelKeyAction::PassThrough
    }

    #[inline]
    pub fn is_remote_foreground(&self) -> bool {
        self.active_classification != RemoteClientClassification::NotRemote
    }

    /// 是否允许通过低级键盘钩子拦截并改发 `PostMessageW`（RawInput 类远控严禁截钩改发）。
    #[inline]
    pub fn should_tunnel_system_hotkeys_via_post_message(&self) -> bool {
        self.settings.enabled
            && self.settings.hotkey_tunnel_enabled
            && self.active_classification == RemoteClientClassification::StandardRemote
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn excludes_wslg_msrdc_and_cloaked_windows_while_protecting_raw_input_clients() {
        let settings = RemoteMasterSettings {
            enabled: true,
            ..Default::default()
        };
        let mut engine = RemoteMasterEngine::new(settings);

        // 1. WSLg 后台 msrdc.exe 必须严格排除
        let wslg = RemoteWindowProbe {
            process_image_path: r"C:\Program Files\WSL\msrdc.exe",
            class_name: "RAIL_WINDOW",
            window_title: "RemoteApp",
            visible: true,
            iconic: false,
            dwm_cloaked: 0,
            on_current_virtual_desktop: true,
            width_px: 1920,
            height_px: 1080,
        };
        assert_eq!(engine.classify_window(&wslg), RemoteClientClassification::NotRemote);

        // 2. 真实 mstsc.exe 正常识别为标准远控，允许隧道直通
        let rdp = RemoteWindowProbe {
            process_image_path: r"C:\Windows\System32\mstsc.exe",
            class_name: "TscShellContainerClass",
            window_title: "Prod Server",
            visible: true,
            iconic: false,
            dwm_cloaked: 0,
            on_current_virtual_desktop: true,
            width_px: 1920,
            height_px: 1080,
        };
        assert!(engine.on_foreground_changed(&rdp));
        assert!(engine.should_tunnel_system_hotkeys_via_post_message());

        // 3. Parsec / VMware RawInput 类远控：挂起本地热键但严禁截钩子改发 PostMessage
        let parsec = RemoteWindowProbe {
            process_image_path: r"C:\Program Files\Parsec\parsecd.exe",
            class_name: "SDL_app",
            window_title: "Parsec",
            visible: true,
            iconic: false,
            dwm_cloaked: 0,
            on_current_virtual_desktop: true,
            width_px: 1920,
            height_px: 1080,
        };
        assert!(engine.on_foreground_changed(&parsec));
        assert!(!engine.should_tunnel_system_hotkeys_via_post_message());

        // 4. DWMWA_CLOAKED != 0 或切离当前虚拟桌面的 ToDesk 窗必须过滤防焦点穿透
        let cloaked_todesk = RemoteWindowProbe {
            process_image_path: r"C:\Program Files\ToDesk\ToDesk.exe",
            class_name: "ToDesk_Remote",
            window_title: "ToDesk",
            visible: true,
            iconic: false,
            dwm_cloaked: 2, // DWM_CLOAKED_SHELL
            on_current_virtual_desktop: false,
            width_px: 1920,
            height_px: 1080,
        };
        assert!(!engine.on_foreground_changed(&cloaked_todesk));
        assert!(!engine.is_remote_foreground());
    }

    #[test]
    fn emergency_flush_contains_exact_8_modifiers_and_3_mouse_buttons() {
        let plan = build_emergency_flush_plan();
        assert_eq!(plan.len(), 11);
        let key_ups = plan
            .iter()
            .filter(|item| matches!(item, EmergencyFlushItem::KeyUp { .. }))
            .count();
        let mouse_ups = plan
            .iter()
            .filter(|item| matches!(item, EmergencyFlushItem::MouseUp { .. }))
            .count();
        assert_eq!(key_ups, 8);
        assert_eq!(mouse_ups, 3);

        let win32_inputs = build_emergency_flush_inputs();
        assert_eq!(win32_inputs.len(), 11);
    }

    #[test]
    fn emergency_shortcut_parser_blocks_hard_blocked_and_plain_shift_letters() {
        let ok = parse_emergency_shortcut("Ctrl+Alt+Backspace");
        assert!(ok.valid && ok.ctrl && ok.alt && ok.vk == VK_BACK);

        assert!(!parse_emergency_shortcut("Win+L").valid);
        assert!(!parse_emergency_shortcut("Alt+Tab").valid);
        assert!(!parse_emergency_shortcut("Shift+A").valid);
        assert!(!parse_emergency_shortcut("F12").valid);
    }

    #[test]
    fn defaults_disabled_and_recognizes_all_22_processes_and_11_classes() {
        let defaults = RemoteMasterSettings::default();
        assert!(!defaults.enabled);
        assert_eq!(DEFAULT_REMOTE_TARGET_PROCESSES.len(), 22);
        assert_eq!(DEFAULT_REMOTE_TARGET_CLASSES.len(), 11);

        let hydrated = RemoteMasterSettings::from_config_values(None, None, None);
        assert!(!hydrated.enabled);
        assert_eq!(hydrated.target_processes.len(), 22);
        assert_eq!(hydrated.target_classes.len(), 11);

        let enabled_settings = RemoteMasterSettings {
            enabled: true,
            ..Default::default()
        };
        let mut engine = RemoteMasterEngine::new(enabled_settings);
        for proc_name in ["mstsc.exe", "RustDesk.exe", "ToDesk.exe", "AnyDesk.exe", "SunloginClient.exe", "TeamViewer.exe"] {
            let probe = RemoteWindowProbe {
                process_image_path: proc_name,
                class_name: "",
                window_title: proc_name,
                visible: true,
                iconic: false,
                dwm_cloaked: 0,
                on_current_virtual_desktop: true,
                width_px: 1280,
                height_px: 720,
            };
            assert_eq!(
                engine.classify_window(&probe),
                RemoteClientClassification::StandardRemote,
                "must classify {proc_name} as StandardRemote"
            );
            assert!(engine.on_foreground_changed_with_hwnd(0x1001, &probe).is_remote);
            assert_eq!(engine.active_process(), proc_name);
        }
    }

    #[test]
    fn ime_sanitizer_uses_zero_layout_switch_and_protects_sogou_tsf_and_per_window_mode() {
        use windows::Win32::UI::TextServices::TF_PROFILETYPE_INPUTPROCESSOR;

        struct MockIme {
            per_window: bool,
            hkl_by_hwnd: std::collections::HashMap<usize, isize>,
            open_by_hwnd: std::collections::HashMap<usize, bool>,
            active_profile: Mutex<Option<TsfInputProfile>>,
            fg_hwnd: usize,
            calls: Arc<Mutex<Vec<String>>>,
        }
        impl ImeLayoutBackend for MockIme {
            fn current_hkl_for_hwnd(&self, hwnd: usize) -> isize {
                *self.hkl_by_hwnd.get(&hwnd).unwrap_or(&0)
            }
            fn find_english_hkl(&self) -> isize {
                0x0409_0409
            }
            fn post_switch_layout(&self, hwnd: usize, hkl: isize) {
                self.calls
                    .lock()
                    .unwrap()
                    .push(format!("switch:{hwnd:#x}:{hkl:#x}"));
            }
            fn post_ime_open_status(&self, hwnd: usize, open: bool) {
                self.calls
                    .lock()
                    .unwrap()
                    .push(format!("ime:{hwnd:#x}:{open}"));
            }
            fn current_foreground_hwnd(&self) -> usize {
                self.fg_hwnd
            }
            fn is_per_window_input_method(&self) -> bool {
                self.per_window
            }
            fn query_ime_open_status(&self, hwnd: usize) -> Option<bool> {
                self.open_by_hwnd.get(&hwnd).copied()
            }
            fn capture_active_tsf_profile(&self) -> Option<TsfInputProfile> {
                *self.active_profile.lock().unwrap()
            }
            fn activate_tsf_profile(&self, profile: &TsfInputProfile) -> bool {
                self.calls
                    .lock()
                    .unwrap()
                    .push(format!("tsf_activate:{:#06x}:{:02x}", profile.langid, profile.clsid[0]));
                *self.active_profile.lock().unwrap() = Some(*profile);
                true
            }
        }

        let probe_local = RemoteWindowProbe {
            process_image_path: r"C:\Apps\Antigravity.exe",
            class_name: "Chrome_WidgetWin_1",
            window_title: "Antigravity",
            visible: true,
            iconic: false,
            dwm_cloaked: 0,
            on_current_virtual_desktop: true,
            width_px: 1920,
            height_px: 1080,
        };
        let probe_todesk = RemoteWindowProbe {
            process_image_path: r"C:\Program Files\ToDesk\ToDesk.exe",
            class_name: "ToDesk_Remote",
            window_title: "ToDesk",
            visible: true,
            iconic: false,
            dwm_cloaked: 0,
            on_current_virtual_desktop: true,
            width_px: 1280,
            height_px: 720,
        };
        let probe_vmware = RemoteWindowProbe {
            process_image_path: r"C:\Program Files\VMware\vmware.exe",
            class_name: "VMUIFrame",
            window_title: "VMware",
            visible: true,
            iconic: false,
            dwm_cloaked: 0,
            on_current_virtual_desktop: true,
            width_px: 1280,
            height_px: 720,
        };

        // 场景 1：每窗独立输入法 (SPI_GETTHREADLOCALINPUTSETTINGS == true)
        // ToDesk(0x0409) -> VMware(0x0409) -> 切回 Antigravity(0x0804 搜狗)：
        // 严禁读取远控窗 0x0409 污染快照，严禁发送任何 WM_INPUTLANGCHANGEREQUEST，离场绝不碰 cur_fg！
        {
            let mut hkl_map = std::collections::HashMap::new();
            hkl_map.insert(0x300, 0x0804_0804);
            hkl_map.insert(0x100, 0x0409_0409);
            hkl_map.insert(0x200, 0x0409_0409);
            let ime = MockIme {
                per_window: true,
                hkl_by_hwnd: hkl_map,
                open_by_hwnd: std::collections::HashMap::from([(0x300, true)]),
                active_profile: Mutex::new(None),
                fg_hwnd: 0x300,
                calls: Arc::new(Mutex::new(Vec::new())),
            };
            let mut engine = RemoteMasterEngine::new(RemoteMasterSettings {
                enabled: true,
                ime_sanitizer_enabled: true,
                ..Default::default()
            });
            let tr0 = engine.on_foreground_changed_with_hwnd(0x300, &probe_local);
            engine.apply_transition_ime(&tr0, &ime);

            let tr_a = engine.on_foreground_changed_with_hwnd(0x100, &probe_todesk);
            engine.apply_transition_ime(&tr_a, &ime);
            assert!(engine.is_ime_sanitized());
            assert_eq!(engine.saved_hkl(), 0);

            let tr_b = engine.on_foreground_changed_with_hwnd(0x200, &probe_vmware);
            engine.apply_transition_ime(&tr_b, &ime);
            assert!(engine.is_ime_sanitized());

            let tr_exit = engine.on_foreground_changed_with_hwnd(0x300, &probe_local);
            engine.apply_transition_ime(&tr_exit, &ime);
            assert!(!engine.is_ime_sanitized());

            let log = ime.calls.lock().unwrap().clone();
            assert_eq!(log, vec!["ime:0x100:false", "ime:0x200:false"]);
        }

        // 场景 2：全局共享输入法 (per_window == false) + 搜狗 TSF 中文态 + 远控 A -> B + 外部意外漂移成微软拼音
        // 离开远控时必须通过 TSF ActivateProfile 精准恢复搜狗并恢复中文态，绝不发 WM_INPUTLANGCHANGEREQUEST(0x0804)！
        {
            let sogou_profile = TsfInputProfile {
                profile_type: TF_PROFILETYPE_INPUTPROCESSOR,
                langid: 0x0804,
                clsid: [0xA1; 16],
                guid_profile: [0xB2; 16],
                hkl: 0x0804_0804,
            };
            let ms_pinyin_profile = TsfInputProfile {
                profile_type: TF_PROFILETYPE_INPUTPROCESSOR,
                langid: 0x0804,
                clsid: [0x99; 16],
                guid_profile: [0x88; 16],
                hkl: 0x0804_0804,
            };
            let ime = MockIme {
                per_window: false,
                hkl_by_hwnd: std::collections::HashMap::from([
                    (0x300, 0x0804_0804),
                    (0x100, 0x0409_0409),
                    (0x200, 0x0409_0409),
                ]),
                open_by_hwnd: std::collections::HashMap::from([(0x300, true)]),
                active_profile: Mutex::new(Some(sogou_profile)),
                fg_hwnd: 0x300,
                calls: Arc::new(Mutex::new(Vec::new())),
            };
            let mut engine = RemoteMasterEngine::new(RemoteMasterSettings {
                enabled: true,
                ime_sanitizer_enabled: true,
                ..Default::default()
            });
            let tr0 = engine.on_foreground_changed_with_hwnd(0x300, &probe_local);
            engine.apply_transition_ime(&tr0, &ime);

            let tr_a = engine.on_foreground_changed_with_hwnd(0x100, &probe_todesk);
            engine.apply_transition_ime(&tr_a, &ime);
            assert_eq!(engine.saved_hkl(), 0x0804_0804);

            // 模拟远控 A -> B 切窗，保留原始本地快照不被 B 的 0x0409 覆盖
            let tr_b = engine.on_foreground_changed_with_hwnd(0x200, &probe_vmware);
            engine.apply_transition_ime(&tr_b, &ime);
            assert_eq!(engine.saved_hkl(), 0x0804_0804);

            // 模拟外部把全局 TSF Profile 偷偷漂移成了微软拼音
            *ime.active_profile.lock().unwrap() = Some(ms_pinyin_profile);

            let tr_exit = engine.on_foreground_changed_with_hwnd(0x300, &probe_local);
            engine.apply_transition_ime(&tr_exit, &ime);
            assert!(!engine.is_ime_sanitized());

            let log = ime.calls.lock().unwrap().clone();
            assert_eq!(
                log,
                vec![
                    "ime:0x100:false",
                    "ime:0x200:false",
                    "tsf_activate:0x0804:a1",
                    "ime:0x300:true",
                ]
            );
        }

        // 场景 3：全局共享模式下，本地窗进入远控前本身处于英文半角态 (open=false) -> 切回时绝不强行切中文！
        {
            let ime = MockIme {
                per_window: false,
                hkl_by_hwnd: std::collections::HashMap::from([(0x300, 0x0804_0804)]),
                open_by_hwnd: std::collections::HashMap::from([(0x300, false)]),
                active_profile: Mutex::new(None),
                fg_hwnd: 0x300,
                calls: Arc::new(Mutex::new(Vec::new())),
            };
            let mut engine = RemoteMasterEngine::new(RemoteMasterSettings {
                enabled: true,
                ime_sanitizer_enabled: true,
                ..Default::default()
            });
            let tr0 = engine.on_foreground_changed_with_hwnd(0x300, &probe_local);
            engine.apply_transition_ime(&tr0, &ime);
            let tr_a = engine.on_foreground_changed_with_hwnd(0x100, &probe_todesk);
            engine.apply_transition_ime(&tr_a, &ime);
            let tr_exit = engine.on_foreground_changed_with_hwnd(0x300, &probe_local);
            engine.apply_transition_ime(&tr_exit, &ime);

            let log = ime.calls.lock().unwrap().clone();
            assert_eq!(log, vec!["ime:0x100:false"]);
        }

        // 场景 4：冷启动首次前景就是远控窗 (未见过本地窗，远控自身为 0x0409) -> 离场绝不倒灌 0x0409 英文给本地窗！
        {
            let ime = MockIme {
                per_window: false,
                hkl_by_hwnd: std::collections::HashMap::from([(0x100, 0x0409_0409)]),
                open_by_hwnd: std::collections::HashMap::new(),
                active_profile: Mutex::new(None),
                fg_hwnd: 0x300,
                calls: Arc::new(Mutex::new(Vec::new())),
            };
            let mut engine = RemoteMasterEngine::new(RemoteMasterSettings {
                enabled: true,
                ime_sanitizer_enabled: true,
                ..Default::default()
            });
            let tr_a = engine.on_foreground_changed_with_hwnd(0x100, &probe_todesk);
            engine.apply_transition_ime(&tr_a, &ime);
            assert_eq!(engine.saved_hkl(), 0);
            let tr_exit = engine.on_foreground_changed_with_hwnd(0x300, &probe_local);
            engine.apply_transition_ime(&tr_exit, &ime);
            let log = ime.calls.lock().unwrap().clone();
            assert_eq!(log, vec!["ime:0x100:false"]);
        }
    }

    #[test]
    fn double_right_ctrl_and_tunnel_post_message_behave_accurately() {
        let mut engine = RemoteMasterEngine::new(RemoteMasterSettings {
            enabled: true,
            hotkey_tunnel_enabled: true,
            emergency_flush_enabled: true,
            double_right_ctrl_trigger: true,
            ..Default::default()
        });
        let rdp = RemoteWindowProbe {
            process_image_path: "mstsc.exe",
            class_name: "TscShellContainerClass",
            window_title: "RDP",
            visible: true,
            iconic: false,
            dwm_cloaked: 0,
            on_current_virtual_desktop: true,
            width_px: 1280,
            height_px: 720,
        };
        assert!(engine.on_foreground_changed_with_hwnd(0x500, &rdp).is_remote);

        // 1. 双击右 Ctrl 触发急救冲刷（400ms 窗内且无其他键插入）
        assert_eq!(
            engine.evaluate_low_level_key(&RemoteKeyEvalContext {
                vk_code: VK_RCONTROL,
                is_key_up: true,
                now_tick_ms: 1000,
                bypass_injected_for_test: true,
                ..Default::default()
            }),
            RemoteTunnelKeyAction::PassThrough
        );
        assert_eq!(
            engine.evaluate_low_level_key(&RemoteKeyEvalContext {
                vk_code: VK_RCONTROL,
                is_key_up: true,
                now_tick_ms: 1250,
                bypass_injected_for_test: true,
                ..Default::default()
            }),
            RemoteTunnelKeyAction::ConsumeAndEmergencyFlush
        );

        // 2. Ctrl+Alt+Backspace 专用急救快捷键触发
        assert_eq!(
            engine.evaluate_low_level_key(&RemoteKeyEvalContext {
                vk_code: VK_BACK,
                live_logical_mod_mask: APP_MOD_MASK_CTRL | APP_MOD_MASK_ALT,
                now_tick_ms: 2000,
                bypass_injected_for_test: true,
                ..Default::default()
            }),
            RemoteTunnelKeyAction::ConsumeAndEmergencyFlush
        );

        // 3. 标准远控窗口隧道转发 Win / Alt+Tab / Ctrl+Shift+Esc，并放行 Win+Ctrl+Right
        assert!(matches!(
            engine.evaluate_low_level_key(&RemoteKeyEvalContext {
                vk_code: VK_LWIN,
                scan_code: 0x5B,
                now_tick_ms: 2100,
                bypass_injected_for_test: true,
                ..Default::default()
            }),
            RemoteTunnelKeyAction::TunnelPostToForeground { msg: WM_KEYDOWN, vk: VK_LWIN, .. }
        ));
        assert_eq!(
            engine.evaluate_low_level_key(&RemoteKeyEvalContext {
                vk_code: VK_RIGHT,
                live_logical_mod_mask: APP_MOD_MASK_WIN | APP_MOD_MASK_CTRL,
                now_tick_ms: 2150,
                bypass_injected_for_test: true,
                ..Default::default()
            }),
            RemoteTunnelKeyAction::PassThroughAndReleaseRemoteWin
        );
        assert!(matches!(
            engine.evaluate_low_level_key(&RemoteKeyEvalContext {
                vk_code: VK_TAB,
                live_logical_mod_mask: APP_MOD_MASK_ALT,
                now_tick_ms: 2200,
                bypass_injected_for_test: true,
                ..Default::default()
            }),
            RemoteTunnelKeyAction::TunnelPostToForeground { msg: WM_SYSKEYDOWN, vk: VK_TAB, is_alt_down: true, .. }
        ));

        // 4. RawInput 类远控 (Parsec) 严禁截钩改发 PostMessageW
        let parsec = RemoteWindowProbe {
            process_image_path: "parsecd.exe",
            class_name: "SDL_app",
            window_title: "Parsec",
            visible: true,
            iconic: false,
            dwm_cloaked: 0,
            on_current_virtual_desktop: true,
            width_px: 1280,
            height_px: 720,
        };
        assert!(engine.on_foreground_changed_with_hwnd(0x600, &parsec).is_remote);
        assert_eq!(
            engine.evaluate_low_level_key(&RemoteKeyEvalContext {
                vk_code: VK_TAB,
                live_logical_mod_mask: APP_MOD_MASK_ALT,
                now_tick_ms: 2300,
                bypass_injected_for_test: true,
                ..Default::default()
            }),
            RemoteTunnelKeyAction::PassThrough
        );
    }
}
