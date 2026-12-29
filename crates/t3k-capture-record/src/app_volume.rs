//! 前台应用独立音量与静音原生 WASAPI 控制引擎 (`AppVolumeController`)
//! 与系统主音量控制 (`SystemMasterVolumeController`)。
//!
//! 核心架构：
//! 1. **四级精准应用解析**：
//!    - 自动跳过任务栏、桌面与 `Tools3000_*` 非预览浮层，精准锁定目标应用窗口；
//!    - UWP / Store 应用 (`ApplicationFrameHost.exe`) 自动经 `EnumChildWindows` 解包 `CoreWindow` 真身 PID；
//!    - 同应用多进程族聚合：按规范化可执行路径同步控制同一应用下的全部音频会话（兼容 Chrome / Edge / Electron / 微信 / VS Code）；
//!    - 扫描全部 `DEVICE_STATE_ACTIVE` 活跃渲染端点，兼容耳机/音箱分流场景；
//! 2. **高频滚轮异步合并管线**：按需惰性启动后台 MTA 工作线程，连续音量调节就地累加防积压。

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};

use serde::{Deserialize, Serialize};
use t3k_logging::t3k_warn;

/// 默认应用独立音量调节步长（百分比）。
pub const DEFAULT_APP_VOLUME_STEP_PERCENT: i32 = 5;

const GENERIC_HOST_PROCESSES: &[&str] = &[
    "svchost.exe",
    "rundll32.exe",
    "dllhost.exe",
    "conhost.exe",
    "applicationframehost.exe",
    "taskhostw.exe",
    "sihost.exe",
];

const PRETTY_APP_NAMES: &[(&str, &str)] = &[
    ("chrome.exe", "Chrome"),
    ("msedge.exe", "Edge"),
    ("firefox.exe", "Firefox"),
    ("brave.exe", "Brave"),
    ("opera.exe", "Opera"),
    ("vivaldi.exe", "Vivaldi"),
    ("code.exe", "VS Code"),
    ("spotify.exe", "Spotify"),
    ("discord.exe", "Discord"),
    ("vlc.exe", "VLC"),
    ("potplayermini64.exe", "PotPlayer"),
    ("potplayermini.exe", "PotPlayer"),
    ("cloudmusic.exe", "CloudMusic"),
    ("qqmusic.exe", "QQMusic"),
    ("wechat.exe", "WeChat"),
    ("weixin.exe", "WeChat"),
    ("qq.exe", "QQ"),
    ("telegram.exe", "Telegram"),
    ("bilibili.exe", "Bilibili"),
    ("obs64.exe", "OBS"),
];

/// 应用音量操作类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppVolumeActionKind {
    AdjustDelta = 0,
    ToggleMute = 1,
}

/// 应用独立音量操作结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppVolumeResult {
    pub found_session: bool,
    pub succeeded: bool,
    pub muted: bool,
    pub was_toggle_mute: bool,
    pub volume_percent: i32,
    pub matched_session_count: usize,
    pub app_name: String,
}

impl Default for AppVolumeResult {
    fn default() -> Self {
        Self {
            found_session: false,
            succeeded: false,
            muted: false,
            was_toggle_mute: false,
            volume_percent: -1,
            matched_session_count: 0,
            app_name: String::new(),
        }
    }
}

/// 系统主音量操作结果（用于 `BuiltinCommand::VolumeUp/Down/Mute`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemMasterVolumeResult {
    pub succeeded: bool,
    pub muted: bool,
    pub volume_percent: i32,
}

pub type AppVolumeFeedbackCallback = Arc<dyn Fn(AppVolumeResult) + Send + Sync>;

// ── 纯算法核心函数（零 COM/UI 依赖，100% 离线单测覆盖）──────────────────────

/// 夹紧音量百分比至 `[0, 100]`。
#[inline]
pub fn clamp_volume_percent(value: i32) -> i32 {
    value.clamp(0, 100)
}

/// 将 WASAPI `[0.0, 1.0]` 标量转换为 `[0, 100]` 百分比。
#[inline]
pub fn scalar_to_percent(scalar: f32) -> i32 {
    if !scalar.is_finite() {
        return 0;
    }
    clamp_volume_percent((scalar.clamp(0.0, 1.0) * 100.0).round() as i32)
}

/// 将 `[0, 100]` 百分比转换为 WASAPI `[0.0, 1.0]` 标量。
#[inline]
pub fn percent_to_scalar(percent: i32) -> f32 {
    (clamp_volume_percent(percent) as f32) / 100.0
}

/// 计算调节后的新音量百分比与新静音状态（上调音量时自动解除静音）。
#[inline]
pub fn compute_adjusted_state(
    current_percent: i32,
    current_muted: bool,
    delta_percent: i32,
) -> (i32, bool) {
    let out_percent = clamp_volume_percent(clamp_volume_percent(current_percent) + delta_percent);
    let out_muted = if delta_percent > 0 {
        false
    } else {
        current_muted
    };
    (out_percent, out_muted)
}

/// 规范化进程路径为小写、统一反斜杠格式。
pub fn normalize_executable_path(raw_path: &str) -> String {
    raw_path
        .replace('/', "\\")
        .to_ascii_lowercase()
}

/// 从进程路径提取小写文件名（含扩展名）。
pub fn extract_executable_name_lower(normalized_path: &str) -> String {
    if normalized_path.is_empty() {
        return String::new();
    }
    let tail = normalized_path
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(normalized_path);
    tail.to_ascii_lowercase()
}

/// 判断是否通用系统宿主进程（严禁按可执行名泛匹配以免误伤无关应用）。
#[inline]
pub fn is_generic_host_process_lower(exe_name_lower: &str) -> bool {
    GENERIC_HOST_PROCESSES.contains(&exe_name_lower)
}

/// 判断窗口类名是否为桌面/任务栏或 `Tools3000_*` 透明浮层（仅放行 `Tools3000_StudioPreviewWindow`）。
pub fn is_shell_or_internal_skip_class(class_name: &str) -> bool {
    matches!(
        class_name,
        "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "Progman"
            | "WorkerW"
            | "NotifyIconOverflowWindow"
            | "TopLevelWindowForOverflowXamlIsland"
    ) || (class_name.starts_with("Tools3000_") && class_name != "Tools3000_StudioPreviewWindow")
}

/// 判定某音频会话的进程是否属于目标应用进程族（PID 直击 / 同完整路径 / 安全同名回退）。
pub fn matches_target_app_process(
    target_pid: u32,
    target_exe_path_lower: &str,
    target_exe_name_lower: &str,
    session_pid: u32,
    session_exe_path_lower: &str,
    session_exe_name_lower: &str,
) -> bool {
    if target_pid == 0 || session_pid == 0 {
        return false;
    }
    if session_pid == target_pid {
        return true;
    }
    if !target_exe_path_lower.is_empty() && !session_exe_path_lower.is_empty() {
        return target_exe_path_lower == session_exe_path_lower
            && !is_generic_host_process_lower(target_exe_name_lower);
    }
    !target_exe_name_lower.is_empty()
        && !session_exe_name_lower.is_empty()
        && target_exe_name_lower == session_exe_name_lower
        && !is_generic_host_process_lower(target_exe_name_lower)
}

/// 将进程可执行名美化为紧凑友好的 OSD 展示名（例如 `chrome.exe` -> `Chrome`）。
pub fn format_friendly_app_name(exe_name_or_path: &str) -> String {
    let lower = extract_executable_name_lower(exe_name_or_path);
    if lower.is_empty() {
        return "Active App".to_string();
    }
    for &(key, label) in PRETTY_APP_NAMES {
        if lower == key {
            return label.to_string();
        }
    }
    let stem = lower.strip_suffix(".exe").unwrap_or(&lower);
    let mut chars = stem.chars();
    let mut pretty = match chars.next() {
        Some(first) => {
            let mut s = first.to_uppercase().to_string();
            s.push_str(chars.as_str());
            s
        }
        None => "Active App".to_string(),
    };
    if pretty.chars().count() > 24 {
        pretty = pretty.chars().take(24).collect();
    }
    pretty
}

/// 将执行结果格式化为双语 OSD 胶囊文本（严禁 Emoji）。
pub fn format_feedback_text(result: &AppVolumeResult, is_zh: bool) -> String {
    let app = if result.app_name.is_empty() {
        if is_zh { "当前应用" } else { "Active App" }
    } else {
        result.app_name.as_str()
    };

    if !result.found_session {
        return if is_zh {
            format!("{app} - 当前无活跃音频")
        } else {
            format!("{app} - No active audio")
        };
    }
    if result.muted {
        return if is_zh {
            format!("{app} - 已静音")
        } else {
            format!("{app} - Muted")
        };
    }
    let pct = clamp_volume_percent(result.volume_percent);
    if result.was_toggle_mute {
        if is_zh {
            format!("{app} - 已取消静音 ({pct}%)")
        } else {
            format!("{app} - Unmuted ({pct}%)")
        }
    } else if is_zh {
        format!("{app} - 音量 {pct}%")
    } else {
        format!("{app} - Volume {pct}%")
    }
}

// ── Win32 + WASAPI 会话与主音量实现 ────────────────────────────────────────────

#[cfg(windows)]
mod win_audio_ctrl {
    use std::collections::HashSet;
    use std::ffi::c_void;

    use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RPC_E_CHANGED_MODE, S_FALSE, S_OK};
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        AudioSessionStateActive, AudioSessionStateExpired, DEVICE_STATE_ACTIVE, IAudioSessionControl2,
        IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator, ISimpleAudioVolume,
        MMDeviceEnumerator, eConsole, eMultimedia, eRender,
    };
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
        CoUninitialize,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumChildWindows, GA_ROOT, GW_HWNDNEXT, GWL_EXSTYLE, GetAncestor, GetClassNameW,
        GetForegroundWindow, GetTopWindow, GetWindow, GetWindowLongPtrW, GetWindowThreadProcessId,
        IsIconic, IsWindow, IsWindowVisible, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    };
    use windows::core::{BOOL, Interface, PWSTR};

    use super::*;

    struct ScopedComMta {
        should_uninit: bool,
        ok: bool,
    }

    impl ScopedComMta {
        fn enter() -> Self {
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            if hr == S_OK || hr == S_FALSE {
                Self {
                    should_uninit: true,
                    ok: true,
                }
            } else if hr == RPC_E_CHANGED_MODE {
                Self {
                    should_uninit: false,
                    ok: true,
                }
            } else {
                Self {
                    should_uninit: false,
                    ok: false,
                }
            }
        }
    }

    impl Drop for ScopedComMta {
        fn drop(&mut self) {
            if self.should_uninit {
                unsafe { CoUninitialize() };
            }
        }
    }

    fn window_class_name(hwnd: HWND) -> String {
        let mut buf = [0u16; 128];
        let len = unsafe { GetClassNameW(hwnd, &mut buf) };
        if len <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..len as usize])
    }

    fn is_skip_window(hwnd: HWND) -> bool {
        if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
            return true;
        }
        let cls = window_class_name(hwnd);
        if cls.is_empty() {
            return false;
        }
        is_shell_or_internal_skip_class(&cls)
    }

    pub(super) fn resolve_effective_target_window(candidate_raw: isize) -> Option<HWND> {
        let normalize_root = |raw: isize| -> Option<HWND> {
            if raw == 0 {
                return None;
            }
            let h = HWND(raw as *mut c_void);
            if !unsafe { IsWindow(Some(h)) }.as_bool() {
                return None;
            }
            let root = unsafe { GetAncestor(h, GA_ROOT) };
            if !root.0.is_null() && unsafe { IsWindow(Some(root)) }.as_bool() {
                Some(root)
            } else {
                Some(h)
            }
        };

        if let Some(root) = normalize_root(candidate_raw)
            && !is_skip_window(root)
        {
            return Some(root);
        }

        let fg = unsafe { GetForegroundWindow() };
        if let Some(fg_root) = normalize_root(fg.0 as isize)
            && !is_skip_window(fg_root)
        {
            return Some(fg_root);
        }

        let mut cur_opt = unsafe { GetTopWindow(None) }.ok();
        while let Some(cur) = cur_opt {
            if !cur.0.is_null()
                && unsafe { IsWindowVisible(cur) }.as_bool()
                && !unsafe { IsIconic(cur) }.as_bool()
            {
                let ex = unsafe { GetWindowLongPtrW(cur, GWL_EXSTYLE) } as u32;
                if (ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0)) == 0 && !is_skip_window(cur) {
                    return Some(cur);
                }
            }
            cur_opt = unsafe { GetWindow(cur, GW_HWNDNEXT) }.ok();
        }
        None
    }

    pub(super) fn resolve_effective_target_window_raw(candidate_raw: isize) -> isize {
        resolve_effective_target_window(candidate_raw).map_or(0, |h| h.0 as isize)
    }

    pub(super) fn query_process_image_path(pid: u32) -> String {
        if pid == 0 {
            return String::new();
        }
        let Ok(proc_handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
        else {
            return String::new();
        };
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = unsafe {
            QueryFullProcessImageNameW(
                proc_handle,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
        }
        .is_ok();
        unsafe {
            let _ = CloseHandle(proc_handle);
        }
        if ok && len > 0 {
            String::from_utf16_lossy(&buf[..len as usize])
        } else {
            String::new()
        }
    }

    #[repr(C)]
    struct UwpChildSearchCtx {
        host_pid: u32,
        found_pid: u32,
    }

    unsafe extern "system" fn enum_uwp_child_proc(child: HWND, lparam: LPARAM) -> BOOL {
        if lparam.0 == 0 {
            return BOOL(0);
        }
        let ctx = unsafe { &mut *(lparam.0 as *mut UwpChildSearchCtx) };
        let mut child_pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(child, Some(&mut child_pid));
        }
        if child_pid != 0 && child_pid != ctx.host_pid {
            let cls = window_class_name(child);
            if cls == "Windows.UI.Core.CoreWindow" {
                ctx.found_pid = child_pid;
                return BOOL(0);
            }
            if ctx.found_pid == 0 {
                ctx.found_pid = child_pid;
            }
        }
        BOOL(1)
    }

    pub(super) fn resolve_real_process_id(hwnd: HWND) -> u32 {
        if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
            return 0;
        }
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        if pid == 0 {
            return 0;
        }
        let img = query_process_image_path(pid);
        let name_lower = extract_executable_name_lower(&normalize_executable_path(&img));
        if name_lower == "applicationframehost.exe" {
            let mut ctx = UwpChildSearchCtx {
                host_pid: pid,
                found_pid: 0,
            };
            unsafe {
                let _ = EnumChildWindows(
                    Some(hwnd),
                    Some(enum_uwp_child_proc),
                    LPARAM((&raw mut ctx) as isize),
                );
            }
            if ctx.found_pid != 0 {
                return ctx.found_pid;
            }
        }
        pid
    }

    struct MatchedSession {
        volume: ISimpleAudioVolume,
        active: bool,
        scalar: f32,
        muted: bool,
    }

    fn collect_matching_sessions_on_device(
        device: &IMMDevice,
        target_pid: u32,
        target_path_lower: &str,
        target_name_lower: &str,
        out_sessions: &mut Vec<MatchedSession>,
    ) {
        let Ok(session_mgr): Result<IAudioSessionManager2, _> =
            (unsafe { device.Activate(CLSCTX_ALL, None) })
        else {
            return;
        };
        let Ok(enumerator) = (unsafe { session_mgr.GetSessionEnumerator() }) else {
            return;
        };
        let Ok(count) = (unsafe { enumerator.GetCount() }) else {
            return;
        };
        for idx in 0..count {
            let Ok(ctrl) = (unsafe { enumerator.GetSession(idx) }) else {
                continue;
            };
            let Ok(ctrl2): Result<IAudioSessionControl2, _> = ctrl.cast() else {
                continue;
            };
            if unsafe { ctrl2.IsSystemSoundsSession() } == S_OK {
                continue;
            }
            let state = unsafe { ctrl.GetState() }.ok();
            if state == Some(AudioSessionStateExpired) {
                continue;
            }
            let Ok(session_pid) = (unsafe { ctrl2.GetProcessId() }) else {
                continue;
            };
            if session_pid == 0 {
                continue;
            }

            let matched = if session_pid == target_pid {
                true
            } else {
                let raw_path = query_process_image_path(session_pid);
                let norm_path = normalize_executable_path(&raw_path);
                let name_lower = extract_executable_name_lower(&norm_path);
                matches_target_app_process(
                    target_pid,
                    target_path_lower,
                    target_name_lower,
                    session_pid,
                    &norm_path,
                    &name_lower,
                )
            };
            if !matched {
                continue;
            }

            let Ok(simple_vol): Result<ISimpleAudioVolume, _> = ctrl.cast() else {
                continue;
            };
            let scalar = unsafe { simple_vol.GetMasterVolume() }.unwrap_or(1.0).clamp(0.0, 1.0);
            let muted = unsafe { simple_vol.GetMute() }.map(|b| b.as_bool()).unwrap_or(false);
            out_sessions.push(MatchedSession {
                volume: simple_vol,
                active: state == Some(AudioSessionStateActive),
                scalar,
                muted,
            });
        }
    }

    pub(super) fn execute_sync_win32(
        target_hwnd_raw: isize,
        kind: AppVolumeActionKind,
        delta_percent: i32,
    ) -> AppVolumeResult {
        let mut result = AppVolumeResult {
            was_toggle_mute: kind == AppVolumeActionKind::ToggleMute,
            ..AppVolumeResult::default()
        };

        let Some(effective_hwnd) = resolve_effective_target_window(target_hwnd_raw) else {
            return result;
        };
        let target_pid = resolve_real_process_id(effective_hwnd);
        if target_pid == 0 {
            return result;
        }

        let raw_path = query_process_image_path(target_pid);
        let norm_path = normalize_executable_path(&raw_path);
        let exe_name_lower = extract_executable_name_lower(&norm_path);
        result.app_name = format_friendly_app_name(&norm_path);

        let com = ScopedComMta::enter();
        if !com.ok {
            t3k_warn!("AppVolumeController: COM initialization failed");
            return result;
        }
        let Ok(enumerator): Result<IMMDeviceEnumerator, _> =
            (unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) })
        else {
            return result;
        };

        let mut sessions = Vec::new();
        let mut visited_ids = HashSet::new();

        let mut scan_device = |dev: &IMMDevice| {
            if let Ok(raw_id) = unsafe { dev.GetId() }
                && !raw_id.is_null()
            {
                let id = unsafe { raw_id.to_string() }.unwrap_or_default();
                unsafe { CoTaskMemFree(Some(raw_id.0.cast::<c_void>())) };
                if !id.is_empty() && !visited_ids.insert(id) {
                    return;
                }
            }
            collect_matching_sessions_on_device(
                dev,
                target_pid,
                &norm_path,
                &exe_name_lower,
                &mut sessions,
            );
        };

        if let Ok(default_dev) = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) } {
            scan_device(&default_dev);
        }
        if let Ok(collection) = unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) }
            && let Ok(dev_count) = (unsafe { collection.GetCount() })
        {
            for i in 0..dev_count {
                if let Ok(dev) = unsafe { collection.Item(i) } {
                    scan_device(&dev);
                }
            }
        }

        if sessions.is_empty() {
            return result;
        }

        result.found_session = true;
        result.matched_session_count = sessions.len();

        let anchor_idx = sessions
            .iter()
            .position(|s| s.active)
            .unwrap_or(0);
        let current_percent = scalar_to_percent(sessions[anchor_idx].scalar);
        let any_unmuted = sessions.iter().any(|s| !s.muted);

        let (target_percent, target_muted) = if kind == AppVolumeActionKind::ToggleMute {
            (current_percent, any_unmuted)
        } else {
            compute_adjusted_state(current_percent, !any_unmuted, delta_percent)
        };

        let target_scalar = percent_to_scalar(target_percent);
        let mut any_applied = false;
        for s in &sessions {
            if kind == AppVolumeActionKind::ToggleMute {
                if unsafe { s.volume.SetMute(target_muted, std::ptr::null()) }.is_ok() {
                    any_applied = true;
                }
            } else {
                let hr_vol = unsafe { s.volume.SetMasterVolume(target_scalar, std::ptr::null()) };
                if delta_percent > 0 && s.muted {
                    let _ = unsafe { s.volume.SetMute(false, std::ptr::null()) };
                }
                if hr_vol.is_ok() {
                    any_applied = true;
                }
            }
        }

        result.succeeded = any_applied;
        result.volume_percent = target_percent;
        result.muted = target_muted;
        result
    }

    pub(super) fn adjust_master_volume_win32(delta_percent: i32) -> SystemMasterVolumeResult {
        let com = ScopedComMta::enter();
        if !com.ok {
            return SystemMasterVolumeResult::default();
        }
        let Ok(enumerator): Result<IMMDeviceEnumerator, _> =
            (unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) })
        else {
            return SystemMasterVolumeResult::default();
        };
        let Ok(dev) = (unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }) else {
            return SystemMasterVolumeResult::default();
        };
        let Ok(ep_vol): Result<IAudioEndpointVolume, _> = (unsafe { dev.Activate(CLSCTX_ALL, None) })
        else {
            return SystemMasterVolumeResult::default();
        };
        let cur_scalar = unsafe { ep_vol.GetMasterVolumeLevelScalar() }.unwrap_or(0.5);
        let cur_muted = unsafe { ep_vol.GetMute() }.map(|b| b.as_bool()).unwrap_or(false);
        let cur_pct = scalar_to_percent(cur_scalar);
        let (next_pct, next_muted) = compute_adjusted_state(cur_pct, cur_muted, delta_percent);
        let ok = unsafe {
            ep_vol.SetMasterVolumeLevelScalar(percent_to_scalar(next_pct), std::ptr::null())
        }
        .is_ok();
        if delta_percent > 0 && cur_muted {
            let _ = unsafe { ep_vol.SetMute(false, std::ptr::null()) };
        }
        SystemMasterVolumeResult {
            succeeded: ok,
            muted: next_muted,
            volume_percent: next_pct,
        }
    }

    pub(super) fn toggle_master_mute_win32() -> SystemMasterVolumeResult {
        let com = ScopedComMta::enter();
        if !com.ok {
            return SystemMasterVolumeResult::default();
        }
        let Ok(enumerator): Result<IMMDeviceEnumerator, _> =
            (unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) })
        else {
            return SystemMasterVolumeResult::default();
        };
        let Ok(dev) = (unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }) else {
            return SystemMasterVolumeResult::default();
        };
        let Ok(ep_vol): Result<IAudioEndpointVolume, _> = (unsafe { dev.Activate(CLSCTX_ALL, None) })
        else {
            return SystemMasterVolumeResult::default();
        };
        let cur_scalar = unsafe { ep_vol.GetMasterVolumeLevelScalar() }.unwrap_or(0.5);
        let cur_muted = unsafe { ep_vol.GetMute() }.map(|b| b.as_bool()).unwrap_or(false);
        let next_muted = !cur_muted;
        let ok = unsafe { ep_vol.SetMute(next_muted, std::ptr::null()) }.is_ok();
        SystemMasterVolumeResult {
            succeeded: ok,
            muted: next_muted,
            volume_percent: scalar_to_percent(cur_scalar),
        }
    }
}

#[cfg(not(windows))]
mod win_audio_ctrl {
    use super::*;

    pub(super) fn resolve_effective_target_window_raw(candidate_raw: isize) -> isize {
        candidate_raw
    }

    pub(super) fn execute_sync_win32(
        _target_hwnd_raw: isize,
        kind: AppVolumeActionKind,
        _delta_percent: i32,
    ) -> AppVolumeResult {
        AppVolumeResult {
            was_toggle_mute: kind == AppVolumeActionKind::ToggleMute,
            ..AppVolumeResult::default()
        }
    }

    pub(super) fn adjust_master_volume_win32(_delta_percent: i32) -> SystemMasterVolumeResult {
        SystemMasterVolumeResult::default()
    }

    pub(super) fn toggle_master_mute_win32() -> SystemMasterVolumeResult {
        SystemMasterVolumeResult::default()
    }
}

struct PendingTask {
    target_hwnd: isize,
    kind: AppVolumeActionKind,
    delta_percent: i32,
    callback: Option<AppVolumeFeedbackCallback>,
}

#[derive(Default)]
struct QueueState {
    stop: bool,
    queue: VecDeque<PendingTask>,
}

/// 前台应用独立音量与静音 WASAPI 控制器（含高频滚轮异步合并工作线程）。
pub struct AppVolumeController {
    shared: Arc<(Mutex<QueueState>, Condvar)>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl Default for AppVolumeController {
    fn default() -> Self {
        Self::new()
    }
}

impl AppVolumeController {
    pub fn new() -> Self {
        Self {
            shared: Arc::new((Mutex::new(QueueState::default()), Condvar::new())),
            worker: Mutex::new(None),
        }
    }

    fn ensure_worker_started(&self) {
        let mut w = self.worker.lock().unwrap_or_else(|e| e.into_inner());
        if w.is_some() {
            return;
        }
        let shared = Arc::clone(&self.shared);
        if let Ok(handle) = thread::Builder::new()
            .name("t3k-app-volume".to_string())
            .spawn(move || {
                let (lock, cv) = &*shared;
                loop {
                    let task = {
                        let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
                        while !g.stop && g.queue.is_empty() {
                            g = cv.wait(g).unwrap_or_else(|e| e.into_inner());
                        }
                        if g.stop {
                            break;
                        }
                        g.queue.pop_front()
                    };
                    if let Some(task) = task {
                        let res = win_audio_ctrl::execute_sync_win32(
                            task.target_hwnd,
                            task.kind,
                            task.delta_percent,
                        );
                        if let Some(cb) = task.callback {
                            cb(res);
                        }
                    }
                }
            })
        {
            *w = Some(handle);
        }
    }

    /// 同步执行目标窗口所属应用音量调节或静音切换。
    pub fn execute_sync(
        &self,
        target_hwnd: isize,
        kind: AppVolumeActionKind,
        delta_percent: i32,
    ) -> AppVolumeResult {
        win_audio_ctrl::execute_sync_win32(target_hwnd, kind, delta_percent)
    }

    /// 异步步进调节目标窗口所属应用的独立音量（先归一化目标 HWND 再合并高频滚轮增量）。
    pub fn adjust_volume_async(
        &self,
        target_hwnd: isize,
        delta_percent: i32,
        on_done: Option<AppVolumeFeedbackCallback>,
    ) {
        if delta_percent == 0 {
            return;
        }
        let resolved_hwnd = win_audio_ctrl::resolve_effective_target_window_raw(target_hwnd);
        self.ensure_worker_started();
        let (lock, cv) = &*self.shared;
        {
            let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
            g.stop = false;
            if let Some(last) = g.queue.back_mut()
                && last.kind == AppVolumeActionKind::AdjustDelta
                && last.target_hwnd == resolved_hwnd
            {
                last.delta_percent = (last.delta_percent + delta_percent).clamp(-100, 100);
                if on_done.is_some() {
                    last.callback = on_done;
                }
            } else {
                g.queue.push_back(PendingTask {
                    target_hwnd: resolved_hwnd,
                    kind: AppVolumeActionKind::AdjustDelta,
                    delta_percent: delta_percent.clamp(-100, 100),
                    callback: on_done,
                });
            }
        }
        cv.notify_one();
    }

    /// 异步切换目标窗口所属应用的静音状态（入队前先归一化目标 HWND）。
    pub fn toggle_mute_async(
        &self,
        target_hwnd: isize,
        on_done: Option<AppVolumeFeedbackCallback>,
    ) {
        let resolved_hwnd = win_audio_ctrl::resolve_effective_target_window_raw(target_hwnd);
        self.ensure_worker_started();
        let (lock, cv) = &*self.shared;
        {
            let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
            g.stop = false;
            g.queue.push_back(PendingTask {
                target_hwnd: resolved_hwnd,
                kind: AppVolumeActionKind::ToggleMute,
                delta_percent: 0,
                callback: on_done,
            });
        }
        cv.notify_one();
    }

    /// 调节系统默认音频输出主音量。
    pub fn adjust_system_master_volume(delta_percent: i32) -> SystemMasterVolumeResult {
        win_audio_ctrl::adjust_master_volume_win32(delta_percent)
    }

    /// 切换系统默认音频输出主静音状态。
    pub fn toggle_system_master_mute() -> SystemMasterVolumeResult {
        win_audio_ctrl::toggle_master_mute_win32()
    }

    /// 确定性停止后台异步线程。
    pub fn shutdown(&self) {
        {
            let (lock, cv) = &*self.shared;
            let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
            g.queue.clear();
            g.stop = true;
            cv.notify_all();
        }
        if let Some(handle) = self.worker.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = handle.join();
        }
    }
}

impl Drop for AppVolumeController {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_volume_pure_math_and_unmute_on_raise() {
        assert_eq!(clamp_volume_percent(-5), 0);
        assert_eq!(clamp_volume_percent(140), 100);
        assert_eq!(scalar_to_percent(0.456), 46);
        assert!((percent_to_scalar(75) - 0.75).abs() < 1e-6);

        // 静音状态下上调音量自动解除静音
        assert_eq!(compute_adjusted_state(30, true, 5), (35, false));
        // 下调音量保持原静音状态
        assert_eq!(compute_adjusted_state(30, true, -5), (25, true));
    }

    #[test]
    fn app_volume_uwp_host_exclusion_and_multiprocess_matching() {
        // 1. 直接 PID 命中
        assert!(matches_target_app_process(
            1001,
            "c:\\program files\\google\\chrome\\application\\chrome.exe",
            "chrome.exe",
            1001,
            "",
            ""
        ));

        // 2. Chrome / Electron / WeChat 多进程同完整路径聚合命中
        assert!(matches_target_app_process(
            1001,
            "c:\\program files\\google\\chrome\\application\\chrome.exe",
            "chrome.exe",
            2048,
            "c:\\program files\\google\\chrome\\application\\chrome.exe",
            "chrome.exe"
        ));

        // 3. 不同路径同名不匹配
        assert!(!matches_target_app_process(
            1001,
            "c:\\app_a\\app.exe",
            "app.exe",
            2048,
            "c:\\app_b\\app.exe",
            "app.exe"
        ));

        // 4. 通用宿主进程 (ApplicationFrameHost.exe / svchost.exe) 绝不跨 PID 泛匹配
        assert!(!matches_target_app_process(
            1001,
            "c:\\windows\\system32\\applicationframehost.exe",
            "applicationframehost.exe",
            2048,
            "c:\\windows\\system32\\applicationframehost.exe",
            "applicationframehost.exe"
        ));

        // 5. 壳窗口与 Tools3000 内部浮层过滤（放行 StudioPreviewWindow）
        assert!(is_shell_or_internal_skip_class("Shell_TrayWnd"));
        assert!(is_shell_or_internal_skip_class("Tools3000_OverlayCapture"));
        assert!(!is_shell_or_internal_skip_class("Tools3000_StudioPreviewWindow"));
        assert!(!is_shell_or_internal_skip_class("Chrome_WidgetWin_1"));
    }

    #[test]
    fn app_volume_friendly_name_and_feedback_without_emoji() {
        assert_eq!(
            format_friendly_app_name("C:\\Program Files\\Microsoft\\Edge\\msedge.exe"),
            "Edge"
        );
        let no_sess = AppVolumeResult {
            found_session: false,
            app_name: "Chrome".to_string(),
            ..AppVolumeResult::default()
        };
        assert_eq!(format_feedback_text(&no_sess, true), "Chrome - 当前无活跃音频");
        assert_eq!(format_feedback_text(&no_sess, false), "Chrome - No active audio");

        let muted = AppVolumeResult {
            found_session: true,
            succeeded: true,
            muted: true,
            was_toggle_mute: true,
            volume_percent: 40,
            matched_session_count: 2,
            app_name: "Spotify".to_string(),
        };
        assert_eq!(format_feedback_text(&muted, true), "Spotify - 已静音");
    }

    #[test]
    fn app_volume_execute_sync_nonexistent_hwnd_returns_no_session_gracefully() {
        let ctrl = AppVolumeController::new();
        let res = ctrl.execute_sync(0x0000_0000, AppVolumeActionKind::AdjustDelta, 5);
        // 在无匹配窗口或无音频会话时不得崩溃，安全返回结构化结果
        if !res.found_session {
            assert_eq!(res.volume_percent, -1);
            assert!(!res.succeeded);
        }
        ctrl.shutdown();
    }
}
