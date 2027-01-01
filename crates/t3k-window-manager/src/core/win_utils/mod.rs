// ─────────────────────────────────────────────────────────────────────────────
// core/win_utils/mod.rs — 跨平台窗口管理核心类型、纯规则函数与 Win32 PAL 导出
// ─────────────────────────────────────────────────────────────────────────────

use crate::core::geometry::RectI;
use crate::core::json::JsonValue;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

#[cfg(feature = "windows-pal")]
mod win32_a;
#[cfg(feature = "windows-pal")]
mod win32_b;
#[cfg(feature = "windows-pal")]
pub use win32_a::*;
#[cfg(feature = "windows-pal")]
pub use win32_b::*;

static SYNTHETIC_FG_UNLOCK_UP_SEQ: AtomicU64 = AtomicU64::new(0);
static PHYS_ALT_HELD: AtomicBool = AtomicBool::new(false);
static KBD_HOOK_INSTALLED: AtomicBool = AtomicBool::new(false);

pub fn set_hook_runtime_state(kbd_installed: bool, phys_alt_held: bool, unlock_up_seq: u64) {
    KBD_HOOK_INSTALLED.store(kbd_installed, Ordering::Release);
    PHYS_ALT_HELD.store(phys_alt_held, Ordering::Release);
    SYNTHETIC_FG_UNLOCK_UP_SEQ.store(unlock_up_seq, Ordering::Release);
}

#[inline]
pub(crate) fn synthetic_fg_unlock_up_seq() -> u64 {
    SYNTHETIC_FG_UNLOCK_UP_SEQ.load(Ordering::Acquire)
}

#[inline]
pub(crate) fn is_phys_alt_held() -> bool {
    if PHYS_ALT_HELD.load(Ordering::Acquire) {
        return true;
    }
    #[cfg(feature = "windows-pal")]
    if !KBD_HOOK_INSTALLED.load(Ordering::Acquire) {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            GetAsyncKeyState, VK_LMENU, VK_MENU, VK_RMENU,
        };
        return unsafe {
            ((GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0)
                || ((GetAsyncKeyState(VK_LMENU.0 as i32) as u16 & 0x8000) != 0)
                || ((GetAsyncKeyState(VK_RMENU.0 as i32) as u16 & 0x8000) != 0)
        };
    }
    false
}

#[inline]
pub(crate) fn is_kbd_hook_installed() -> bool {
    KBD_HOOK_INSTALLED.load(Ordering::Acquire)
}

pub trait HookRuntimeBridge: Send + Sync {
    fn clear_stale_phys_alt_bits(&self);
    fn format_recent_hook_diag(&self, max_items: usize) -> String;
}

static HOOK_RUNTIME_BRIDGE: std::sync::OnceLock<std::sync::Arc<dyn HookRuntimeBridge>> =
    std::sync::OnceLock::new();

pub fn register_hook_runtime_bridge(bridge: std::sync::Arc<dyn HookRuntimeBridge>) {
    let _ = HOOK_RUNTIME_BRIDGE.set(bridge);
}

pub fn clear_stale_phys_alt_bits() {
    if let Some(b) = HOOK_RUNTIME_BRIDGE.get() {
        b.clear_stale_phys_alt_bits();
    }
}

pub fn format_recent_hook_diag(max_items: usize) -> String {
    if let Some(b) = HOOK_RUNTIME_BRIDGE.get() {
        b.format_recent_hook_diag(max_items)
    } else {
        String::new()
    }
}

#[derive(Debug, Clone)]
pub struct MonitorInfo {
    pub hmonitor: isize,
    pub id: String,
    pub device_name: String,
    pub friendly_name: String,
    pub physical_rect: RectI,
    pub work_rect: RectI,
    pub dpi: u32,
    pub scale_percent: u32,
    pub is_primary: bool,
}

impl MonitorInfo {
    pub fn to_json(&self) -> JsonValue {
        let mut obj = JsonValue::object();
        obj.insert("id", JsonValue::String(self.id.clone()));
        obj.insert("name", JsonValue::String(self.friendly_name.clone()));
        obj.insert("deviceName", JsonValue::String(self.device_name.clone()));
        obj.insert("friendlyName", JsonValue::String(self.friendly_name.clone()));
        obj.insert("width", JsonValue::from_i32(self.physical_rect.width()));
        obj.insert("height", JsonValue::from_i32(self.physical_rect.height()));
        obj.insert("physicalRect", self.physical_rect.to_json());
        obj.insert("workRect", self.work_rect.to_json());
        obj.insert("dpi", JsonValue::from_u64(self.dpi as u64));
        obj.insert("scalePercent", JsonValue::from_u64(self.scale_percent as u64));
        obj.insert("isPrimary", JsonValue::Bool(self.is_primary));
        obj
    }
}

pub fn monitors_to_json(monitors: &[MonitorInfo]) -> JsonValue {
    let mut arr = JsonValue::array();
    for m in monitors {
        arr.push(m.to_json());
    }
    arr
}

pub fn monitor_for_point(x: i32, y: i32, monitors: &[MonitorInfo]) -> Option<MonitorInfo> {
    if monitors.is_empty() {
        return None;
    }
    if let Some(m) = monitors.iter().find(|m| m.physical_rect.contains_point(x, y)) {
        return Some(m.clone());
    }
    monitors.iter().find(|m| m.is_primary).or_else(|| monitors.first()).cloned()
}

#[derive(Debug, Clone)]
pub struct RealWindowSnapshot {
    pub process_name: String,
    pub rect: RectI,
    pub is_maximized: bool,
}

pub const DWM_CLOAKED_SHELL_FLAG: u32 = 2;
pub const CHILD_UI_SHUTDOWN_LEVEL: u32 = 0x300;
pub(crate) const NATIVE_TASK_SWITCHER_EXACT_CLASSES: &[&str] = &[
    "MultitaskingViewFrame",
    "TaskSwitcherWnd",
    "TaskSwitcherOverlayWnd",
    "ForegroundStaging",
];
pub(crate) const NATIVE_TASK_SWITCHER_XAML_HOST_CLASS: &str = "XamlExplorerHostIslandWindow";
pub(crate) const EXPLORER_PROCESS_NAME: &str = "explorer.exe";

pub fn is_uwp_frame_class(class_name: &str) -> bool {
    class_name.eq_ignore_ascii_case("ApplicationFrameWindow")
}

pub fn is_windows_native_task_switcher_window(
    class_name: &str,
    process_name_opt: Option<&str>,
) -> bool {
    let cls = class_name.trim();
    if cls.is_empty() {
        return false;
    }
    if NATIVE_TASK_SWITCHER_EXACT_CLASSES
        .iter()
        .any(|&c| cls.eq_ignore_ascii_case(c))
    {
        return true;
    }
    if cls.eq_ignore_ascii_case(NATIVE_TASK_SWITCHER_XAML_HOST_CLASS) {
        return match process_name_opt.map(str::trim).filter(|s| !s.is_empty()) {
            Some(proc_name) => {
                let base = proc_name.rsplit(['\\', '/']).next().unwrap_or(proc_name);
                base.eq_ignore_ascii_case(EXPLORER_PROCESS_NAME)
            }
            None => true,
        };
    }
    false
}

#[inline]
pub(crate) fn wide_eq_ascii_ignore_case(wide: &[u16], ascii: &str) -> bool {
    let bytes = ascii.as_bytes();
    if wide.len() != bytes.len() {
        return false;
    }
    wide.iter()
        .zip(bytes.iter())
        .all(|(&w, &b)| w <= 0x7F && (w as u8).eq_ignore_ascii_case(&b))
}

pub fn should_treat_window_as_cloaked(
    cloaked_flags: u32,
    class_name: &str,
    is_minimized: bool,
    on_current_desktop: bool,
) -> bool {
    if cloaked_flags == 0 {
        return false;
    }
    if is_uwp_frame_class(class_name)
        && is_minimized
        && cloaked_flags == DWM_CLOAKED_SHELL_FLAG
        && on_current_desktop
    {
        return false;
    }
    true
}

pub(crate) fn collect_unique_attach_tids(cur_tid: u32, candidates: &[u32]) -> Vec<u32> {
    let mut out = Vec::with_capacity(candidates.len());
    for &tid in candidates {
        if tid != 0 && tid != cur_tid && !out.contains(&tid) {
            out.push(tid);
        }
    }
    out
}

pub fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    let mut i = 0;
    while i + 3 <= input.len() {
        let n = ((input[i] as u32) << 16) | ((input[i + 1] as u32) << 8) | (input[i + 2] as u32);
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(TABLE[((n >> 6) & 63) as usize] as char);
        out.push(TABLE[(n & 63) as usize] as char);
        i += 3;
    }
    let rem = input.len() - i;
    if rem == 1 {
        let n = (input[i] as u32) << 16;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push('=');
        out.push('=');
    } else if rem == 2 {
        let n = ((input[i] as u32) << 16) | ((input[i + 1] as u32) << 8);
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(TABLE[((n >> 6) & 63) as usize] as char);
        out.push('=');
    }
    out
}

pub fn strip_executable_from_cmdline(cmdline: &str) -> String {
    let trimmed = cmdline.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Some(rest) = trimmed.strip_prefix('"') {
        if let Some(end_q) = rest.find('"') {
            return rest[end_q + 1..].trim().to_string();
        }
        return String::new();
    }
    if let Some(sp) = trimmed.find(char::is_whitespace) {
        trimmed[sp..].trim().to_string()
    } else {
        String::new()
    }
}

#[inline]
pub(crate) fn should_run_alt_unlock_stage(
    allow_alt_unlock: bool,
    async_alt_down: bool,
    phys_alt_held: bool,
    kbd_hook_installed: bool,
) -> bool {
    if !allow_alt_unlock {
        return false;
    }
    if kbd_hook_installed {
        !phys_alt_held
    } else {
        !async_alt_down
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ForegroundActivationStep {
    DirectSetForeground,
    MaskedAltUnlockDirect,
    AttachForegroundOnly,
    AttachForegroundAndTarget,
}

#[inline]
pub(crate) fn resolve_foreground_activation_plan(
    allow_alt_unlock: bool,
    async_alt_down: bool,
    phys_alt_held: bool,
    kbd_hook_installed: bool,
) -> &'static [ForegroundActivationStep] {
    if should_run_alt_unlock_stage(
        allow_alt_unlock,
        async_alt_down,
        phys_alt_held,
        kbd_hook_installed,
    ) {
        &[
            ForegroundActivationStep::DirectSetForeground,
            ForegroundActivationStep::MaskedAltUnlockDirect,
            ForegroundActivationStep::AttachForegroundOnly,
            ForegroundActivationStep::AttachForegroundAndTarget,
        ]
    } else {
        &[
            ForegroundActivationStep::DirectSetForeground,
            ForegroundActivationStep::AttachForegroundOnly,
            ForegroundActivationStep::AttachForegroundAndTarget,
        ]
    }
}

#[inline]
pub(crate) fn should_wait_synthetic_alt_unlock_drain(
    kbd_hook_installed: bool,
    sent_events: u32,
) -> bool {
    kbd_hook_installed && sent_events >= 4
}

#[inline]
pub(crate) fn should_poll_foreground_settle(sf_returned_ok: bool, already_foreground: bool) -> bool {
    sf_returned_ok && !already_foreground
}

pub fn write_text_file_atomic(path: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, content.as_bytes()).map_err(|e| format!("write tmp failed: {e}"))?;
    if std::fs::rename(&tmp, path).is_err() {
        let res = std::fs::write(path, content.as_bytes())
            .map_err(|e| format!("write target failed: {e}"));
        let _ = std::fs::remove_file(&tmp);
        return res;
    }
    Ok(())
}

pub fn default_powertoys_layouts_path() -> Option<std::path::PathBuf> {
    let local_app = std::env::var_os("LOCALAPPDATA")?;
    Some(
        std::path::PathBuf::from(local_app)
            .join("Microsoft")
            .join("PowerToys")
            .join("FancyZones")
            .join("custom-layouts.json"),
    )
}

pub fn resolve_windows_explorer_exe() -> String {
    if let Ok(windir) = std::env::var("WINDIR") {
        let p = Path::new(&windir).join("explorer.exe");
        if p.is_file() {
            return p.to_string_lossy().into_owned();
        }
    }
    "explorer.exe".to_string()
}

#[cfg(all(test, feature = "windows-pal"))]
use win32_a::TRAY_RECOVERY_HWNDS;
#[cfg(test)]
mod tests;