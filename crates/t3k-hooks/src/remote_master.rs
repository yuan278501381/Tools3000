//! 远程协助主控增强策略引擎 (`RemoteMasterEngine`)。
//!
//! 核心不变量：
//! 1. 精准排除 WSLg 后台 RAIL/RDP 代理（如 `C:\Program Files\WSL\msrdc.exe`、`RAIL_WINDOW`、`RemoteApp`）；
//! 2. Raw Input / 自有低级键盘钩子类远控（Parsec/Moonlight/VMware/VirtualBox/GameViewer/UURemote）
//!    严禁截断钩子改发 `PostMessageW`，避免破坏其原生扫描码捕获引发 `Alt+Tab`/`Win` 死键；
//! 3. 修饰键卡死一键急救完整包含 8 组物理修饰键 (`LCtrl/RCtrl/LAlt/RAlt/LShift/RShift/LWin/RWin`) + 3 组鼠标键；
//! 4. 联合 `DWMWA_CLOAKED` 与虚拟桌面归属过滤隐藏/非当前虚拟桌面远控窗，杜绝跨桌面焦点穿透。

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, MOUSE_EVENT_FLAGS,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_RIGHTUP, MOUSEINPUT, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, IsWindow};

use crate::constants::{
    VK_ADD, VK_BACK, VK_DECIMAL, VK_DELETE, VK_DIVIDE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1,
    VK_HOME, VK_INSERT, VK_LCONTROL, VK_LEFT, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MULTIPLY, VK_NEXT,
    VK_NUMPAD0, VK_PAUSE, VK_PRIOR, VK_RCONTROL, VK_RETURN, VK_RIGHT, VK_RMENU, VK_RSHIFT, VK_RWIN,
    VK_SNAPSHOT, VK_SPACE, VK_SUBTRACT, VK_TAB, VK_UP, WIN_MOD_ALT, WIN_MOD_CONTROL, WIN_MOD_SHIFT,
    WIN_MOD_WIN,
};
use crate::policy::{HotkeySafetyLevel, classify_hotkey_safety};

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

/// 远控策略状态机引擎（可完全离线确定性测试）。
#[derive(Debug, Clone)]
pub struct RemoteMasterEngine {
    settings: RemoteMasterSettings,
    parsed_emergency: ParsedEmergencyShortcut,
    active_classification: RemoteClientClassification,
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
        }
    }

    pub fn settings(&self) -> &RemoteMasterSettings {
        &self.settings
    }

    pub fn update_settings(&mut self, settings: RemoteMasterSettings) {
        self.parsed_emergency = parse_emergency_shortcut(&settings.emergency_shortcut);
        if !settings.enabled {
            self.active_classification = RemoteClientClassification::NotRemote;
        }
        self.settings = settings;
    }

    pub fn parsed_emergency_shortcut(&self) -> ParsedEmergencyShortcut {
        self.parsed_emergency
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

    /// 更新当前前台窗口探测结果并返回是否应挂起本机全局热键。
    pub fn on_foreground_changed(&mut self, probe: &RemoteWindowProbe<'_>) -> bool {
        self.active_classification = self.classify_window(probe);
        self.is_remote_foreground()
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
}
