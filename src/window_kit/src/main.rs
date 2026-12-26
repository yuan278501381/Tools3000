// ─────────────────────────────────────────────────────────────────────────────
// main.rs — Tools3000 WindowKit 独立原生窗口管理引擎入口
//           负责 CLI 一次性命令分发、隐藏控制窗口通信、亚毫秒无阻塞低级钩子转发、
//           WinEvent 动态按需挂接、父进程守护、冷路径内存修剪与极端崩溃零丢窗兜底
// ─────────────────────────────────────────────────────────────────────────────

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod core;
mod features;
mod render;
mod ui_native;
use crate::ui_native as ui_slint;

use crate::core::config::{
    import_powertoys_fancyzones_str, serialize_imported_layouts, SnapTriggerMode, WindowKitConfig,
};
use crate::core::constants::*;
use crate::core::json::parse_json;
use crate::core::logger::{configure_logger, flush_logger, next_trace_id, LogLevel};
use crate::core::topology::VirtualDesktopRegWatcher;
use crate::core::win_utils::{
    apply_child_process_shutdown_priority, default_powertoys_layouts_path,
    emergency_restore_all_tray_windows, enumerate_monitors, install_crash_recovery_guards,
    is_top_level_window, monitors_to_json, query_runtime_stats_json, send_alt_menu_suppress_mask,
    to_wide, trim_working_set_cold_path, write_text_file_atomic, ActionTargetOverrideGuard,
};
use crate::features::alt_drag::AltDragManager;
use crate::features::always_on_top::{
    notify_host_always_on_top_result, AlwaysOnTopManager, AlwaysOnTopToggleOutcome,
};
use crate::features::focus_border::FocusBorderManager;
use crate::features::layout_editor::{EditorCloseOutcome, LayoutEditorManager, OpenEditorRequest};
use crate::features::layout_hub::{
    notify_host_hub_sync, HubEventOutcome, LayoutHubManager, OpenHubRequest,
};
use crate::features::multi_monitor::MultiMonitorManager;
use crate::features::opacity::OpacityManager;
use crate::features::quick_switch::{
    QuickSwitchDelegatedAction, QuickSwitchManager, QUICK_SWITCH_HAS_QUERY, QUICK_SWITCH_IS_OPEN,
};
use crate::features::snap_zones::{
    snap_wheel_step_from_delta, SnapZonesManager, HOOK_SNAP_OVERLAY_VISIBLE,
};
use crate::features::workspace_capture::{StartCaptureRequest, WorkspaceCaptureManager};
use crate::features::workspace_hub::{
    notify_host_open_workspace_manager, notify_host_workspace_dialog_jump,
    OpenWorkspaceHubRequest, WorkspaceHubManager, WorkspaceHubOutcome,
};
use crate::features::workspaces::{
    capture_desktop_snapshot, capture_workspace_v2_json, drain_workspace_runtime_events,
    is_hwnd_suppressed_by_workspace_launch, launch_single_workspace_item_async,
    launch_workspace_async, materialize_workspace_snapshot_json, SingleLaunchMode,
    WorkspaceProgressOverlay, WorkspaceRuntimeEvent,
};
use crate::render::d2d::SharedGraphics;
use std::cell::RefCell;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::{Instant, SystemTime};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT,
    WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::RemoteDesktop::{
    WTSRegisterSessionNotification, WTSUnRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION,
};
use windows::Win32::System::Threading::{
    CreateMutexW, GetCurrentThread, GetCurrentThreadId, OpenProcess, SetThreadPriority,
    WaitForSingleObject, INFINITE, PROCESS_SYNCHRONIZE, THREAD_PRIORITY_HIGHEST,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyboardLayout, VK_BACK, VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_LCONTROL,
    VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_NUMPAD1, VK_NUMPAD9, VK_OEM_2, VK_OEM_3,
    VK_RCONTROL, VK_RETURN, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW,
    GetForegroundWindow, GetMessageW, GetWindowThreadProcessId, KillTimer, LoadCursorW,
    MsgWaitForMultipleObjectsEx,
    PeekMessageW, PostMessageW, PostQuitMessage, PostThreadMessageW, RegisterClassExW,
    RegisterWindowMessageW, SetTimer, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx,
    EVENT_OBJECT_CLOAKED, EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, EVENT_OBJECT_LOCATIONCHANGE,
    EVENT_OBJECT_SHOW, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND,
    EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZESTART, HHOOK,
    IDC_ARROW, KBDLLHOOKSTRUCT, LLKHF_ALTDOWN, LLKHF_EXTENDED, LLKHF_INJECTED, MSG, MSLLHOOKSTRUCT,
    MWMO_INPUTAVAILABLE, OBJID_WINDOW, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMECRITICAL,
    PBT_APMRESUMESUSPEND, PM_NOREMOVE, PM_REMOVE, QS_ALLINPUT, WH_KEYBOARD_LL, WH_MOUSE_LL,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_APP, WM_CLOSE, WM_DISPLAYCHANGE,
    WM_ENDSESSION, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_POWERBROADCAST, WM_QUERYENDSESSION, WM_QUIT, WM_RBUTTONDOWN, WM_RBUTTONUP,
    WM_SETTINGCHANGE, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER, WM_WTSSESSION_CHANGE, WNDCLASSEXW,
    WS_EX_TOOLWINDOW, WS_POPUP, WTS_CONSOLE_CONNECT, WTS_REMOTE_CONNECT, WTS_SESSION_LOCK,
    WTS_SESSION_LOGON, WTS_SESSION_UNLOCK,
};

// ─────────────────────────────────────────────────────────────────────────────
// 1. 低级钩子严格无锁原子共享状态（保障钩子回调 < 0.05ms，绝不阻塞、绝不锁竞争）
// ─────────────────────────────────────────────────────────────────────────────

const SAME_APP_MOD_ALT: u32 = 1 << 0;
const SAME_APP_MOD_CTRL: u32 = 1 << 1;
const SAME_APP_MOD_SHIFT: u32 = 1 << 2;
const SAME_APP_MOD_WIN: u32 = 1 << 3;

static HOOK_CONTROL_HWND: AtomicIsize = AtomicIsize::new(0);
static HOOK_MUTED: AtomicBool = AtomicBool::new(false);
static HOOK_QUICK_SWITCH_ENABLED: AtomicBool = AtomicBool::new(false);
static HOOK_SAME_APP_SWITCH_ENABLED: AtomicBool = AtomicBool::new(false);
/// 动态解析自 config.quick_switch.same_app_hotkey 的触发主键 VK 与修饰键位图（VK=0 表示空串禁用）
static HOOK_SAME_APP_VK: AtomicU32 = AtomicU32::new(VK_OEM_3.0 as u32);
static HOOK_SAME_APP_MODS: AtomicU32 = AtomicU32::new(SAME_APP_MOD_ALT);
static HOOK_ALT_DRAG_ENABLED: AtomicBool = AtomicBool::new(false);
static HOOK_ALT_DRAG_REQUIRE_CTRL: AtomicBool = AtomicBool::new(false);
static HOOK_ALT_DRAG_ACTIVE: AtomicU32 = AtomicU32::new(0); // 0=空闲, 1=移动, 2=缩放
static ALT_DRAG_LATEST_PT: AtomicI64 = AtomicI64::new(0);
static ALT_DRAG_MOVE_PENDING: AtomicBool = AtomicBool::new(false);
static HOOK_OPACITY_WHEEL_ENABLED: AtomicBool = AtomicBool::new(false);
static HOOK_SNAP_DRAGGING: AtomicBool = AtomicBool::new(false);
static HOOK_SNAP_RCLICK_ENABLED: AtomicBool = AtomicBool::new(false);
static HOOK_SNAP_WHEEL_SWITCH_ENABLED: AtomicBool = AtomicBool::new(false);
static HOOK_SNAP_HAS_MULTIPLE_LAYOUTS: AtomicBool = AtomicBool::new(false);
/// 右键触发分屏叠加层时吞掉紧随其后的 WM_RBUTTONUP，防止被拖窗口标题栏弹出系统菜单（复刻 FancyZones）
static HOOK_SNAP_SWALLOW_RBUTTONUP: AtomicBool = AtomicBool::new(false);
/// 吞掉与 Alt+Tab / 动态同应用热键 / QuickSwitch 直通按键配对的 KEYUP，彻底杜绝孤立按键泄漏或系统蜂鸣
static HOOK_SWALLOW_TAB_UP: AtomicBool = AtomicBool::new(false);
static HOOK_SWALLOW_SAME_APP_UP_VK: AtomicU32 = AtomicU32::new(0);
static HOOK_SWALLOW_QS_UP_VK: AtomicU32 = AtomicU32::new(0);
/// 独立输入钩子线程按需装卸目标开关与真实挂载存活观测位
static HOOK_WANT_KBD: AtomicBool = AtomicBool::new(false);
static HOOK_WANT_MOUSE: AtomicBool = AtomicBool::new(false);
static HOOK_KBD_INSTALLED: AtomicBool = AtomicBool::new(false);
static HOOK_MOUSE_INSTALLED: AtomicBool = AtomicBool::new(false);
/// 低级键盘钩子内部无锁原子追踪物理修饰键位图（位 0=LAlt..7=RWin, 位 8=AltGr 伴生假 LCtrl）
static HOOK_PHYS_MODS: AtomicU32 = AtomicU32::new(0);
static HOOK_LAST_LALT_DOWN_TIME: AtomicU32 = AtomicU32::new(0);
static HOOK_LAST_RALT_DOWN_TIME: AtomicU32 = AtomicU32::new(0);
static HOOK_LAST_LCTRL_DOWN_TIME: AtomicU32 = AtomicU32::new(0);
static HOOK_LAST_LCTRL_SCAN: AtomicU32 = AtomicU32::new(0);
static HOOK_LAST_RCTRL_DOWN_TIME: AtomicU32 = AtomicU32::new(0);
static HOOK_LAST_WIN_DOWN_TIME: AtomicU32 = AtomicU32::new(0);
static HOOK_LAST_SHIFT_DOWN_TIME: AtomicU32 = AtomicU32::new(0);
/// 钩子侧即刻感知的 Alt+Tab / 同应用切窗会话激活态：
/// 在首记 Alt+Tab 命中的 0.005ms 即置 true，彻底消除主线程开窗(提取图标 ~20ms)期间极速松开 Alt 漏发 ALT_RELEASED 导致面板卡开！
static HOOK_QS_ALT_SESSION_ACTIVE: AtomicBool = AtomicBool::new(false);
/// 本轮 QuickSwitch Alt 会话启动时间戳（毫秒，用于 UAC/锁屏吞掉 Alt UP 超过 250ms 时的无死锁强制自愈）
static HOOK_QS_ALT_SESSION_START_TIME: AtomicU32 = AtomicU32::new(0);
/// Issue #137 第一道硬锁：Windows 原生 Alt+Tab 会话级黏滞透传标志。
/// 每当在 Alt 按住状态下因全屏静音、远控静音、或检测到系统原生切换器已弹出而将 Alt+Tab 放行给系统时立即置 true；
/// 在物理 Alt 彻底松开或陈旧态安全自愈前，后续所有 Tab / Shift+Tab / Alt+` 无条件放行给 Windows 原生切换器，
/// 彻底根治原生切换器弹出夺焦后 fullscreen_muted 被宿主异步切回 false 导致 Tools3000 速切器中途插队重叠。
static HOOK_NATIVE_ALT_TAB_SESSION: AtomicBool = AtomicBool::new(false);
/// 原生 Alt+Tab 黏滞会话最近活跃的钩子事件时间戳（毫秒，供 UAC/安全桌面丢 Alt UP 后的安全自愈）
static HOOK_NATIVE_ALT_TAB_LAST_TIME: AtomicU32 = AtomicU32::new(0);
/// 本轮物理 Alt 按住期间已通过低级钩子同步注入过 0xE8 菜单/KeyTips 抑制掩码（防重复发送，松开物理 Alt 清零）
static HOOK_ALT_MENU_MASK_ARMED: AtomicBool = AtomicBool::new(false);
/// 低级鼠标钩子消费了 Alt+Drag 或 Alt+滚轮，待物理 Alt UP 放行前零延迟补发 0xE8 掩码（防松手弹出 WinUI 3 KeyTips）
static HOOK_ALT_MENU_MASK_MOUSE_PENDING: AtomicBool = AtomicBool::new(false);
/// 我方合成左 Alt 前台破锁脉冲 (SYNTHETIC_FG_UNLOCK_EXTRA_TAG) 的 LAlt UP 通过低级钩子计数，
/// 供 win_utils::send_masked_alt_foreground_unlock 排空屏障等待本轮 LAlt UP 退场后再切前台，杜绝跨窗劈裂。
static HOOK_SYNTHETIC_UNLOCK_UP_SEQ: AtomicU64 = AtomicU64::new(0);

/// 纯函数：识别我方自身合成的前台破锁/菜单抑制脉冲，供低级键盘钩子首行零重入直通放行。
#[inline]
pub(crate) fn is_own_synthetic_unlock_event(is_injected: bool, extra_info: usize) -> bool {
    is_injected && extra_info == SYNTHETIC_FG_UNLOCK_EXTRA_TAG
}

/// 判定是否在首次吞噬 Alt 组合键进入速切时注入 `0xE8` 菜单/WinUI 3 KeyTips 抑制掩码：
/// - 仅当首次开启速切会话、物理 Alt 仍按下、且当前前台是真实应用窗口（非 Windows 11 Shell 过渡窗口）时注入，
///   既根治 Issue #86 旧前台窗口（尤其是 Win11 新版 WinUI 3 记事本）把被吞噬组合键的 Alt 误判为孤立单敲 Alt 弹出 KeyTips / SC_KEYMENU，
///   又绝不向 ForegroundStaging / MultitaskingViewFrame 等壳层过渡态输入流额外塞键。
#[inline]
pub(crate) fn should_send_alt_menu_suppress_mask(
    was_active: bool,
    phys_alt_held: bool,
    fg_class: &str,
) -> bool {
    !was_active
        && phys_alt_held
        && !crate::features::quick_switch::is_transient_shell_staging_class(fg_class)
}

/// 纯函数：判定在放行物理 Alt UP 之前是否需要同步补发 0xE8 抑制掩码：
/// - 若本轮物理 Alt 按住期间尚未发过掩码（!already_masked），且曾被鼠标钩子消费过 Alt+Drag/滚轮或正提交 Alt+Tab 速切，则必须补发；
/// - 若已发过掩码则绝不重复发；若只是用户正常单敲 Alt 打开菜单（三者均 false）则绝不误拦截。
#[inline]
pub(crate) fn should_send_alt_up_fallback_mask(
    already_masked: bool,
    mouse_alt_combo_pending: bool,
    trigger_alt_release: bool,
) -> bool {
    !already_masked && (mouse_alt_combo_pending || trigger_alt_release)
}

#[inline]
fn try_send_alt_menu_suppress_mask_for_current_fg() {
    let fg = unsafe { GetForegroundWindow() };
    let fg_class = if !fg.0.is_null() {
        crate::core::win_utils::get_window_class_name(fg)
    } else {
        String::new()
    };
    if should_send_alt_menu_suppress_mask(false, true, &fg_class) {
        let _ = send_alt_menu_suppress_mask();
    }
}

/// 32 槽零锁零分配低级键盘钩子诊断环形缓冲（仅记录 Tab/`/Alt/Ctrl/Win 关键事件，热路径耗时 < 4ns）：
/// 仅在 QuickSwitch 出现瞬态失焦等异常路径由主线程按需格式化输出，辅助 1 秒定位外部改键/壳层抢焦/钩子拦截链路。
const HOOK_DIAG_RING_LEN: usize = 32;
static HOOK_DIAG_RING: [AtomicU64; HOOK_DIAG_RING_LEN] = [const { AtomicU64::new(0) }; HOOK_DIAG_RING_LEN];
static HOOK_DIAG_SEQ: AtomicU32 = AtomicU32::new(0);

#[inline]
fn is_hook_diag_watched_vk(vk: u16) -> bool {
    vk == VK_TAB.0
        || vk == VK_OEM_3.0
        || vk == VK_LMENU.0
        || vk == VK_RMENU.0
        || vk == VK_MENU.0
        || vk == VK_LCONTROL.0
        || vk == VK_RCONTROL.0
        || vk == VK_CONTROL.0
        || vk == VK_LWIN.0
        || vk == VK_RWIN.0
}

#[inline]
#[allow(clippy::too_many_arguments)]
fn pack_hook_diag_entry(
    vk: u16,
    msg: u32,
    kb_flags: u32,
    phys_mods: u32,
    async_bits: u8,
    state_bits: u8,
    decision_code: u8,
    time_ms: u32,
) -> u64 {
    let msg_code: u64 = match msg {
        WM_KEYDOWN => 0,
        WM_SYSKEYDOWN => 1,
        WM_KEYUP => 2,
        WM_SYSKEYUP => 3,
        _ => 4,
    };
    let flags_compact: u64 = ((kb_flags & 0x01) as u64) // LLKHF_EXTENDED
        | (((kb_flags >> 4) & 0x01) as u64) << 1        // LLKHF_INJECTED
        | (((kb_flags >> 5) & 0x01) as u64) << 2        // LLKHF_ALTDOWN
        | (((kb_flags >> 7) & 0x01) as u64) << 3;       // LLKHF_UP
    ((vk as u64) & 0xFF)
        | ((msg_code & 0x7) << 8)
        | ((flags_compact & 0xF) << 11)
        | (((phys_mods as u64) & 0x1FF) << 15)
        | (((async_bits as u64) & 0x3F) << 24)
        | (((state_bits as u64) & 0xF) << 30)
        | (((decision_code as u64) & 0xF) << 34)
        | (((time_ms as u64) & 0xFFFF) << 38)
        | (1u64 << 63)
}

#[inline]
#[allow(clippy::too_many_arguments)]
fn record_hook_diag(
    vk: u16,
    msg: u32,
    kb_flags: u32,
    phys_mods: u32,
    async_lalt: bool,
    async_ralt: bool,
    async_lctrl: bool,
    async_rctrl: bool,
    async_shift: bool,
    async_win: bool,
    muted: bool,
    qs_open: bool,
    qs_alt_session: bool,
    qs_enabled: bool,
    decision_code: u8,
    time_ms: u32,
) {
    if !is_hook_diag_watched_vk(vk) {
        return;
    }
    let async_bits: u8 = (if async_lalt { 1 << 0 } else { 0 })
        | (if async_ralt { 1 << 1 } else { 0 })
        | (if async_lctrl { 1 << 2 } else { 0 })
        | (if async_rctrl { 1 << 3 } else { 0 })
        | (if async_shift { 1 << 4 } else { 0 })
        | (if async_win { 1 << 5 } else { 0 });
    let state_bits: u8 = (if muted { 1 << 0 } else { 0 })
        | (if qs_open { 1 << 1 } else { 0 })
        | (if qs_alt_session { 1 << 2 } else { 0 })
        | (if qs_enabled { 1 << 3 } else { 0 });
    let packed = pack_hook_diag_entry(
        vk,
        msg,
        kb_flags,
        phys_mods,
        async_bits,
        state_bits,
        decision_code,
        time_ms,
    );
    let idx = (HOOK_DIAG_SEQ.fetch_add(1, Ordering::Relaxed) as usize) % HOOK_DIAG_RING_LEN;
    HOOK_DIAG_RING[idx].store(packed, Ordering::Release);
}

/// 供主线程（如 QuickSwitch 失焦守卫与前台破锁）无锁查询低级钩子追踪的物理 Alt 按住态，
/// 免疫 winit::force_window_active 等外部 SendInput 假 Alt UP 导致 GetAsyncKeyState(VK_MENU) 短暂归零。
#[inline]
pub(crate) fn is_phys_alt_held() -> bool {
    (HOOK_PHYS_MODS.load(Ordering::Acquire) & (PHYS_MOD_LALT | PHYS_MOD_RALT)) != 0
}

/// 供 win_utils 无锁查询低级键盘钩子是否已真实挂载
#[inline]
pub(crate) fn is_kbd_hook_installed() -> bool {
    HOOK_KBD_INSTALLED.load(Ordering::Acquire)
}

/// 供 win_utils::send_masked_alt_foreground_unlock 排空屏障无锁读取我方合成 LAlt UP 通过钩子的序列号
#[inline]
pub(crate) fn synthetic_fg_unlock_up_seq() -> u64 {
    HOOK_SYNTHETIC_UNLOCK_UP_SEQ.load(Ordering::Acquire)
}

/// 供 QuickSwitch Alt 释放防卡死看门狗在确认物理 Alt 已抬起时无锁清零陈旧 Alt 位
#[inline]
pub(crate) fn clear_stale_phys_alt_bits() {
    let _ = HOOK_PHYS_MODS.fetch_and(
        !(PHYS_MOD_LALT | PHYS_MOD_RALT | PHYS_MOD_ALTGR_LCTRL),
        Ordering::AcqRel,
    );
    HOOK_ALT_MENU_MASK_ARMED.store(false, Ordering::Release);
    HOOK_ALT_MENU_MASK_MOUSE_PENDING.store(false, Ordering::Release);
    reset_native_alt_tab_session();
}

/// 供主线程在 QuickSwitch 异常诊断日志中读取最近 N 条无锁键盘钩子轨迹
pub(crate) fn format_recent_hook_diag(max_items: usize) -> String {
    let count = max_items.clamp(1, HOOK_DIAG_RING_LEN);
    let head = HOOK_DIAG_SEQ.load(Ordering::Acquire);
    let avail = (head as usize).min(count);
    let mut parts = Vec::with_capacity(avail);
    let start = head.wrapping_sub(avail as u32);
    for i in 0..avail {
        let slot = (start.wrapping_add(i as u32) as usize) % HOOK_DIAG_RING_LEN;
        let v = HOOK_DIAG_RING[slot].load(Ordering::Acquire);
        if (v >> 63) == 0 {
            continue;
        }
        let vk = (v & 0xFF) as u16;
        let msg_code = ((v >> 8) & 0x7) as u8;
        let flags = ((v >> 11) & 0xF) as u8;
        let phys = ((v >> 15) & 0x1FF) as u32;
        let async_b = ((v >> 24) & 0x3F) as u8;
        let state_b = ((v >> 30) & 0xF) as u8;
        let dec = ((v >> 34) & 0xF) as u8;
        let t16 = ((v >> 38) & 0xFFFF) as u32;
        let msg_tag = match msg_code {
            0 => "KD",
            1 => "SKD",
            2 => "KU",
            3 => "SKU",
            _ => "?",
        };
        let dec_tag = match dec {
            0 => "PASS",
            1 => "SWAL",
            2 => "STEP",
            3 => "QSK",
            4 => "PAIR_UP",
            5 => "ALT_REL",
            6 => "MUTED",
            7 => "NAT_TAB",
            _ => "?",
        };
        parts.push(format!(
            "@{:05} vk=0x{:02x}/{} fl=0x{:x} pm=0x{:03x} am=0x{:02x} st=0x{:x} -> {}",
            t16, vk, msg_tag, flags, phys, async_b, state_b, dec_tag
        ));
    }
    format!(
        "kbd_inst={} seq={} [{}]",
        HOOK_KBD_INSTALLED.load(Ordering::Acquire),
        head,
        parts.join("; ")
    )
}

const PHYS_MOD_LALT: u32 = 1 << 0;
const PHYS_MOD_RALT: u32 = 1 << 1;
const PHYS_MOD_LCTRL: u32 = 1 << 2;
const PHYS_MOD_RCTRL: u32 = 1 << 3;
const PHYS_MOD_LSHIFT: u32 = 1 << 4;
const PHYS_MOD_RSHIFT: u32 = 1 << 5;
const PHYS_MOD_LWIN: u32 = 1 << 6;
const PHYS_MOD_RWIN: u32 = 1 << 7;
/// 国际键盘布局按右 Alt (AltGr) 时系统合成伴生假 LCtrl 标记位
const PHYS_MOD_ALTGR_LCTRL: u32 = 1 << 8;
/// Windows 驱动为 AltGr 合成假 LCtrl 的特征扫描码
const ALTGR_FAKE_LCTRL_SCAN: u32 = 0x21D;
/// AltGr 伴生 LCtrl 与随后扩展 RMENU 之间的最大时间窗（毫秒，兼容各类键盘驱动/远控转发延迟）
const ALTGR_PAIR_WINDOW_MS: u32 = 15;
/// 物理修饰键位图陈旧位自愈宽限窗（毫秒）：
/// 若某 Ctrl/Win/Shift 位在超过 60ms 后 GetAsyncKeyState 仍回报抬起，说明此前 KEYUP 在远控/UAC/安全桌面丢失，立即自愈清除！
const PHYS_MOD_STALE_HEAL_MS: u32 = 60;
/// 活跃 Alt+Tab 会话期间物理 Alt 丢失 KEYUP 的强制自愈宽限窗（毫秒）：
/// 既保护 60~250ms 内外部 SendInput 假 Alt UP 脉冲不被误清，又在 UAC/安全桌面/锁屏吞掉 Alt UP 超过 250ms 时强制清零并收尾会话，
/// 彻底杜绝全系统 Tab 键被永久吞噬！
const PHYS_ALT_ACTIVE_SESSION_HEAL_MS: u32 = 250;

/// 纯函数：将配置字符串 `sameAppHotkey`（如 `"Alt+\`"` / `"Ctrl+Alt+\`"` / `"Alt+F1"` / `""`）
/// 解析为 Windows 虚拟键码与修饰键位图；空串或无修饰非功能键返回 `None`（即禁用同应用切窗）。
fn parse_same_app_hotkey(raw: &str) -> Option<(u16, u32)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut mods: u32 = 0;
    let mut key_vk: Option<u16> = None;

    // 兼容末尾为 '+'（如 "Alt++"）
    let mut parts: Vec<&str> = Vec::new();
    let mut normalized = trimmed;
    let trailing_plus = normalized.ends_with("++");
    if trailing_plus {
        normalized = &normalized[..normalized.len() - 2];
    }
    for tok in normalized.split('+') {
        let t = tok.trim();
        if !t.is_empty() {
            parts.push(t);
        }
    }
    if trailing_plus {
        parts.push("plus");
    }

    for tok in parts {
        let low = tok.to_ascii_lowercase();
        match low.as_str() {
            "ctrl" | "control" => mods |= SAME_APP_MOD_CTRL,
            "alt" | "menu" => mods |= SAME_APP_MOD_ALT,
            "shift" => mods |= SAME_APP_MOD_SHIFT,
            "win" | "lwin" | "rwin" | "super" | "meta" | "platform" => mods |= SAME_APP_MOD_WIN,
            "`" | "~" | "grave" | "backquote" | "tilde" | "oem_3" | "oem3" => {
                key_vk = Some(VK_OEM_3.0)
            }
            "tab" => key_vk = Some(VK_TAB.0),
            "space" => key_vk = Some(VK_SPACE.0),
            "esc" | "escape" => key_vk = Some(VK_ESCAPE.0),
            "enter" | "return" => key_vk = Some(VK_RETURN.0),
            "backspace" | "back" => key_vk = Some(VK_BACK.0),
            "delete" | "del" => key_vk = Some(0x2E),
            "insert" | "ins" => key_vk = Some(0x2D),
            "home" => key_vk = Some(0x24),
            "end" => key_vk = Some(0x23),
            "pageup" | "pgup" => key_vk = Some(0x21),
            "pagedown" | "pgdn" => key_vk = Some(0x22),
            "up" => key_vk = Some(VK_UP.0),
            "down" => key_vk = Some(VK_DOWN.0),
            "left" => key_vk = Some(0x25),
            "right" => key_vk = Some(0x27),
            "-" | "minus" | "oem_minus" => key_vk = Some(0xBD),
            "=" | "equal" | "plus" | "oem_plus" => key_vk = Some(0xBB),
            "[" | "bracketleft" | "oem_4" => key_vk = Some(0xDB),
            "]" | "bracketright" | "oem_6" => key_vk = Some(0xDD),
            "\\" | "backslash" | "oem_5" => key_vk = Some(0xDC),
            ";" | "semicolon" | "oem_1" => key_vk = Some(0xBA),
            "'" | "quote" | "oem_7" => key_vk = Some(0xDE),
            "," | "comma" | "oem_comma" => key_vk = Some(0xBC),
            "." | "period" | "oem_period" => key_vk = Some(0xBE),
            "/" | "slash" | "oem_2" => key_vk = Some(VK_OEM_2.0),
            other => {
                if let Some(num_str) = other.strip_prefix('f') {
                    if let Ok(n) = num_str.parse::<u16>() {
                        if (1..=24).contains(&n) {
                            key_vk = Some(0x70 + (n - 1));
                            continue;
                        }
                    }
                }
                let mut chars = other.chars();
                if let (Some(ch), None) = (chars.next(), chars.next()) {
                    if ch.is_ascii_alphabetic() {
                        key_vk = Some(ch.to_ascii_uppercase() as u16);
                    } else if ch.is_ascii_digit() {
                        key_vk = Some(ch as u16);
                    } else {
                        return None;
                    }
                } else {
                    return None;
                }
            }
        }
    }

    let vk = key_vk?;
    let is_fn_key = (0x70..=0x87).contains(&vk);
    if mods == 0 && !is_fn_key {
        return None;
    }
    Some((vk, mods))
}

/// 纯函数：判定当前按键与修饰状态是否命中动态配置的 `sameAppHotkey`，
/// 命中返回 `Some(reverse)`（当配置未固定 Shift 时，额外按住 Shift 自动反向循环）。
#[inline]
fn matches_same_app_hotkey(
    vk: u16,
    mods: EffectiveMods,
    target_vk: u16,
    target_mods: u32,
) -> Option<bool> {
    if target_vk == 0 || vk != target_vk {
        return None;
    }
    let req_alt = (target_mods & SAME_APP_MOD_ALT) != 0;
    let req_ctrl = (target_mods & SAME_APP_MOD_CTRL) != 0;
    let req_shift = (target_mods & SAME_APP_MOD_SHIFT) != 0;
    let req_win = (target_mods & SAME_APP_MOD_WIN) != 0;
    if mods.alt != req_alt || mods.ctrl != req_ctrl || mods.win != req_win {
        return None;
    }
    if req_shift {
        if mods.shift {
            Some(false)
        } else {
            None
        }
    } else {
        Some(mods.shift)
    }
}

const WM_HOOK_THREAD_RECONCILE: u32 = WM_APP + 201;
const WM_HOOK_THREAD_REINSTALL: u32 = WM_APP + 202;
static WM_TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct EffectiveMods {
    alt: bool,
    ctrl: bool,
    shift: bool,
    win: bool,
}

/// 纯函数：根据低级键盘事件无锁维护物理修饰键位图（忽略注入键，并识别 AltGr 伴生假 LCtrl）
#[inline]
#[allow(clippy::too_many_arguments)]
fn update_phys_mods_state(
    mut mods: u32,
    mut last_lctrl_time: u32,
    mut last_lctrl_scan: u32,
    vk: u16,
    scan_code: u32,
    flags: u32,
    time: u32,
    is_down: bool,
    is_up: bool,
) -> (u32, u32, u32) {
    // 忽略 LLKHF_INJECTED 注入键，防止宏工具/自动化输入污染真实物理按键位图
    if (flags & LLKHF_INJECTED.0) != 0 {
        return (mods, last_lctrl_time, last_lctrl_scan);
    }
    let extended = (flags & LLKHF_EXTENDED.0) != 0;

    if is_down {
        match vk {
            x if x == VK_LMENU.0 => mods |= PHYS_MOD_LALT,
            x if x == VK_RMENU.0 => {
                mods |= PHYS_MOD_RALT;
                if (mods & PHYS_MOD_LCTRL) != 0
                    && (last_lctrl_scan == ALTGR_FAKE_LCTRL_SCAN
                        || time.wrapping_sub(last_lctrl_time) <= ALTGR_PAIR_WINDOW_MS)
                {
                    mods |= PHYS_MOD_ALTGR_LCTRL;
                }
            }
            x if x == VK_MENU.0 => {
                if extended {
                    mods |= PHYS_MOD_RALT;
                } else {
                    mods |= PHYS_MOD_LALT;
                }
            }
            x if x == VK_LCONTROL.0 => {
                mods |= PHYS_MOD_LCTRL;
                last_lctrl_time = time;
                last_lctrl_scan = scan_code;
                if scan_code == ALTGR_FAKE_LCTRL_SCAN {
                    mods |= PHYS_MOD_ALTGR_LCTRL;
                } else {
                    mods &= !PHYS_MOD_ALTGR_LCTRL;
                }
            }
            x if x == VK_RCONTROL.0 => mods |= PHYS_MOD_RCTRL,
            x if x == VK_CONTROL.0 => {
                if extended {
                    mods |= PHYS_MOD_RCTRL;
                } else {
                    mods |= PHYS_MOD_LCTRL;
                }
            }
            x if x == VK_LSHIFT.0 => mods |= PHYS_MOD_LSHIFT,
            x if x == VK_RSHIFT.0 => mods |= PHYS_MOD_RSHIFT,
            x if x == VK_SHIFT.0 => mods |= PHYS_MOD_LSHIFT,
            x if x == VK_LWIN.0 => mods |= PHYS_MOD_LWIN,
            x if x == VK_RWIN.0 => mods |= PHYS_MOD_RWIN,
            _ => {}
        }
    } else if is_up {
        match vk {
            x if x == VK_LMENU.0 => mods &= !PHYS_MOD_LALT,
            x if x == VK_RMENU.0 => {
                mods &= !PHYS_MOD_RALT;
                if (mods & PHYS_MOD_ALTGR_LCTRL) != 0 {
                    mods &= !(PHYS_MOD_ALTGR_LCTRL | PHYS_MOD_LCTRL);
                }
            }
            x if x == VK_MENU.0 => mods &= !(PHYS_MOD_LALT | PHYS_MOD_RALT),
            x if x == VK_LCONTROL.0 => mods &= !(PHYS_MOD_LCTRL | PHYS_MOD_ALTGR_LCTRL),
            x if x == VK_RCONTROL.0 => mods &= !PHYS_MOD_RCTRL,
            x if x == VK_CONTROL.0 => {
                mods &= !(PHYS_MOD_LCTRL | PHYS_MOD_RCTRL | PHYS_MOD_ALTGR_LCTRL)
            }
            x if x == VK_LSHIFT.0 => mods &= !PHYS_MOD_LSHIFT,
            x if x == VK_RSHIFT.0 => mods &= !PHYS_MOD_RSHIFT,
            x if x == VK_SHIFT.0 => mods &= !(PHYS_MOD_LSHIFT | PHYS_MOD_RSHIFT),
            x if x == VK_LWIN.0 => mods &= !PHYS_MOD_LWIN,
            x if x == VK_RWIN.0 => mods &= !PHYS_MOD_RWIN,
            _ => {}
        }
    }

    (mods, last_lctrl_time, last_lctrl_scan)
}

/// 陈旧物理修饰键位自动自愈：
/// 1) 非 Alt+Tab 会话期间，若任意修饰键位超过 60ms 且 GetAsyncKeyState 回报抬起则立即清零；
/// 2) 即使 `qs_alt_session_active == true`，若双侧物理 Alt (`VK_LMENU` & `VK_RMENU`) 均未按下且持续超过 250ms
///    （如 UAC/安全桌面/锁屏吞掉了 Alt UP），强制自愈清零 `PHYS_MOD_LALT | PHYS_MOD_RALT`，彻底杜绝全系统 Tab 键被永久吞噬！
#[inline]
#[allow(clippy::too_many_arguments)]
fn heal_stale_phys_mods(
    mut mods: u32,
    now_ms: u32,
    last_lalt_ms: u32,
    last_ralt_ms: u32,
    last_lctrl_ms: u32,
    last_rctrl_ms: u32,
    last_win_ms: u32,
    last_shift_ms: u32,
    async_lalt: bool,
    async_ralt: bool,
    async_lctrl: bool,
    async_rctrl: bool,
    async_shift: bool,
    async_win: bool,
    qs_alt_session_active: bool,
) -> u32 {
    if !qs_alt_session_active {
        if (mods & PHYS_MOD_LALT) != 0
            && !async_lalt
            && now_ms.wrapping_sub(last_lalt_ms) > PHYS_MOD_STALE_HEAL_MS
        {
            mods &= !PHYS_MOD_LALT;
        }
        if (mods & PHYS_MOD_RALT) != 0
            && !async_ralt
            && now_ms.wrapping_sub(last_ralt_ms) > PHYS_MOD_STALE_HEAL_MS
        {
            mods &= !(PHYS_MOD_RALT | PHYS_MOD_ALTGR_LCTRL);
        }
    } else if (mods & (PHYS_MOD_LALT | PHYS_MOD_RALT)) != 0 && !async_lalt && !async_ralt {
        // 活跃会话期超过 250ms 仍确认双侧物理 Alt 均抬起 -> UAC/安全桌面/锁屏吞掉 Alt UP，强制自愈清零
        let lalt_stale = (mods & PHYS_MOD_LALT) == 0
            || now_ms.wrapping_sub(last_lalt_ms) > PHYS_ALT_ACTIVE_SESSION_HEAL_MS;
        let ralt_stale = (mods & PHYS_MOD_RALT) == 0
            || now_ms.wrapping_sub(last_ralt_ms) > PHYS_ALT_ACTIVE_SESSION_HEAL_MS;
        if lalt_stale && ralt_stale {
            mods &= !(PHYS_MOD_LALT | PHYS_MOD_RALT | PHYS_MOD_ALTGR_LCTRL);
        }
    }
    if (mods & PHYS_MOD_LCTRL) != 0
        && !async_lctrl
        && now_ms.wrapping_sub(last_lctrl_ms) > PHYS_MOD_STALE_HEAL_MS
    {
        mods &= !(PHYS_MOD_LCTRL | PHYS_MOD_ALTGR_LCTRL);
    }
    if (mods & PHYS_MOD_RCTRL) != 0
        && !async_rctrl
        && now_ms.wrapping_sub(last_rctrl_ms) > PHYS_MOD_STALE_HEAL_MS
    {
        mods &= !PHYS_MOD_RCTRL;
    }
    if (mods & (PHYS_MOD_LWIN | PHYS_MOD_RWIN)) != 0
        && !async_win
        && now_ms.wrapping_sub(last_win_ms) > PHYS_MOD_STALE_HEAL_MS
    {
        mods &= !(PHYS_MOD_LWIN | PHYS_MOD_RWIN);
    }
    if (mods & (PHYS_MOD_LSHIFT | PHYS_MOD_RSHIFT)) != 0
        && !async_shift
        && now_ms.wrapping_sub(last_shift_ms) > PHYS_MOD_STALE_HEAL_MS
    {
        mods &= !(PHYS_MOD_LSHIFT | PHYS_MOD_RSHIFT);
    }
    mods
}

/// 纯函数：判定活跃的 `qs_alt_session_active` 是否因双侧物理 Alt 持续抬起超 250ms 而必须强制收尾会话
#[inline]
#[allow(clippy::too_many_arguments)]
fn should_force_end_stale_qs_alt_session(
    qs_alt_session_active: bool,
    phys_mods_before_heal: u32,
    phys_mods_after_heal: u32,
    async_lalt: bool,
    async_ralt: bool,
    now_ms: u32,
    last_lalt_ms: u32,
    last_ralt_ms: u32,
    session_start_ms: u32,
) -> bool {
    if !qs_alt_session_active || async_lalt || async_ralt {
        return false;
    }
    let alt_mask = PHYS_MOD_LALT | PHYS_MOD_RALT;
    // 情况 1：本轮 heal_stale_phys_mods 刚刚强制清零了滞留的 Alt 位
    if (phys_mods_before_heal & alt_mask) != 0 && (phys_mods_after_heal & alt_mask) == 0 {
        return true;
    }
    // 情况 2：物理位图已无 Alt 位，但会话标志滞留超过 250ms 未收尾
    if (phys_mods_after_heal & alt_mask) == 0 {
        let lalt_expired = last_lalt_ms == 0
            || now_ms.wrapping_sub(last_lalt_ms) > PHYS_ALT_ACTIVE_SESSION_HEAL_MS;
        let ralt_expired = last_ralt_ms == 0
            || now_ms.wrapping_sub(last_ralt_ms) > PHYS_ALT_ACTIVE_SESSION_HEAL_MS;
        let session_expired = session_start_ms == 0
            || now_ms.wrapping_sub(session_start_ms) > PHYS_ALT_ACTIVE_SESSION_HEAL_MS;
        return lalt_expired && ralt_expired && session_expired;
    }
    false
}

/// 融合 LLKHF_ALTDOWN、原子物理修饰键位图与 GetAsyncKeyState 求解有效修饰键状态
/// 1) 严格检查 `(kb_flags & LLKHF_ALTDOWN) != 0` 而非盲目信任 WM_SYSKEYDOWN/WM_SYSKEYUP，防止按 F10 误置 alt=true；
/// 2) 抵御外部注入 Alt UP（phys_mods 忽略 LLKHF_INJECTED，持续锁住物理 Alt 按住态）；
/// 3) 当右 Alt(AltGr) 伴生假 LCtrl 生效时绝不误判为 Ctrl+Alt，避免漏出原生 Alt+Tab。
#[inline]
#[allow(clippy::too_many_arguments)]
fn resolve_effective_mods(
    phys_mods: u32,
    kb_flags: u32,
    _msg: u32,
    async_alt: bool,
    async_lctrl: bool,
    async_rctrl: bool,
    async_shift: bool,
    async_win: bool,
) -> EffectiveMods {
    let altgr_fake_lctrl =
        (phys_mods & PHYS_MOD_RALT) != 0 && (phys_mods & PHYS_MOD_ALTGR_LCTRL) != 0;
    let alt = (kb_flags & LLKHF_ALTDOWN.0) != 0
        || (phys_mods & (PHYS_MOD_LALT | PHYS_MOD_RALT)) != 0
        || async_alt;
    let real_lctrl = (phys_mods & PHYS_MOD_LCTRL) != 0 && !altgr_fake_lctrl;
    let real_rctrl = (phys_mods & PHYS_MOD_RCTRL) != 0;
    let async_real_ctrl = if altgr_fake_lctrl {
        async_rctrl
    } else {
        async_lctrl || async_rctrl
    };
    let ctrl = real_lctrl || real_rctrl || async_real_ctrl;
    let shift = (phys_mods & (PHYS_MOD_LSHIFT | PHYS_MOD_RSHIFT)) != 0 || async_shift;
    let win = (phys_mods & (PHYS_MOD_LWIN | PHYS_MOD_RWIN)) != 0 || async_win;
    EffectiveMods {
        alt,
        ctrl,
        shift,
        win,
    }
}

/// 钩子层 QuickSwitch 按键裁决纯函数（便于离线 100% 单元测试全序列，杜绝连按 Tab 漏出系统原生切屏）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HookQsDecision {
    PassThrough,
    SwallowOnly,
    AltTabStep { reverse: bool, same_app: bool },
    QuickSwitchKey { vk: u16, mod_mask: isize },
}

#[inline]
#[allow(clippy::too_many_arguments)]
fn decide_quick_switch_hook_action_with_hotkey(
    vk: u16,
    is_down: bool,
    is_up: bool,
    mods: EffectiveMods,
    qs_enabled: bool,
    same_app_enabled: bool,
    same_app_vk: u16,
    same_app_mods: u32,
    jis_ime_grave_conflict: bool,
    qs_open: bool,
    qs_alt_session_active: bool,
    has_query: bool,
) -> HookQsDecision {
    let active_qs = qs_open || qs_alt_session_active;

    // 1. QuickSwitch 面板已打开或 Alt+Tab 会话已激活期间：
    //    所有 Tab DOWN/UP（只要不是 Win+Tab）100% 优先吞噬并在我方窗口内部切换，绝不漏给 Windows 原生 Alt+Tab！
    if active_qs && vk == VK_TAB.0 && !mods.win && !mods.ctrl {
        if is_up {
            return HookQsDecision::SwallowOnly;
        }
        if is_down {
            if mods.alt {
                return HookQsDecision::AltTabStep {
                    reverse: mods.shift,
                    same_app: false,
                };
            }
            let mod_mask: isize = if mods.shift { 4 } else { 0 };
            return HookQsDecision::QuickSwitchKey { vk, mod_mask };
        }
    }

    if !is_down {
        return HookQsDecision::PassThrough;
    }

    // 2. 轨道 A：全局增强 Alt+Tab / Alt+Shift+Tab（绝不干扰原生 Ctrl+Alt+Tab 与 Win+Tab）
    if qs_enabled && vk == VK_TAB.0 && mods.alt && !mods.ctrl && !mods.win {
        return HookQsDecision::AltTabStep {
            reverse: mods.shift,
            same_app: false,
        };
    }

    // 3. 轨道 B：独立同应用切窗（动态绑定 config.quick_switch.same_app_hotkey，空串即 same_app_vk == 0 自动禁用）
    //    仅当配置为默认 Alt+` (VK_OEM_3) 时避让日语 IME / JIS `Alt+半角/全角`，自定义热键绝不误伤。
    if same_app_enabled && same_app_vk != 0 {
        let block_jis = jis_ime_grave_conflict
            && same_app_vk == VK_OEM_3.0
            && same_app_mods == SAME_APP_MOD_ALT;
        if !block_jis {
            if let Some(reverse) = matches_same_app_hotkey(vk, mods, same_app_vk, same_app_mods) {
                return HookQsDecision::AltTabStep {
                    reverse,
                    same_app: true,
                };
            }
        }
    }

    // 4. QuickSwitch 已打开态直通键盘流（1-9 秒切、Alt+方向/回车/Esc/退格/空格/斜杠/A-Z 无缝入搜）
    if qs_open && !mods.win {
        let mod_mask: isize = (if mods.alt { 1 } else { 0 })
            | (if mods.ctrl { 2 } else { 0 })
            | (if mods.shift { 4 } else { 0 });

        let is_digit = (0x31..=0x39).contains(&vk)
            || (vk >= VK_NUMPAD1.0 && vk <= VK_NUMPAD9.0);
        let intercept_digit = is_digit && (mods.alt || mods.ctrl || !has_query);
        let intercept_alt_nav_or_search = mods.alt
            && !mods.ctrl
            && (vk == VK_UP.0
                || vk == VK_DOWN.0
                || vk == VK_RETURN.0
                || vk == VK_ESCAPE.0
                || vk == VK_BACK.0
                || vk == VK_SPACE.0
                || vk == VK_OEM_2.0
                || (0x41..=0x5A).contains(&vk));

        if intercept_digit || intercept_alt_nav_or_search {
            return HookQsDecision::QuickSwitchKey { vk, mod_mask };
        }
    }

    HookQsDecision::PassThrough
}

#[cfg(test)]
#[inline]
#[allow(clippy::too_many_arguments)]
fn decide_quick_switch_hook_action(
    vk: u16,
    is_down: bool,
    is_up: bool,
    mods: EffectiveMods,
    qs_enabled: bool,
    same_app_enabled: bool,
    jis_ime_grave_conflict: bool,
    qs_open: bool,
    qs_alt_session_active: bool,
    has_query: bool,
) -> HookQsDecision {
    decide_quick_switch_hook_action_with_hotkey(
        vk,
        is_down,
        is_up,
        mods,
        qs_enabled,
        same_app_enabled,
        VK_OEM_3.0,
        SAME_APP_MOD_ALT,
        jis_ime_grave_conflict,
        qs_open,
        qs_alt_session_active,
        has_query,
    )
}

/// 纯函数：裁决 Alt 抬起事件是否应当通知 QuickSwitch 提交切换，并返回更新后的物理修饰键位图。
/// 1) 严格过滤我方前台解锁掩码脉冲（is_injected && extra_info == SYNTHETIC_FG_UNLOCK_EXTRA_TAG）；
/// 2) 放行真实物理 Alt UP；
/// 3) 兼容第三方合法改键工具/鼠标侧键/外设宏在速切活跃期内发送的注入 Alt UP（当物理 Alt 已不在按下态时提交切换），
///    彻底解决改键映射 Alt+Tab 后“松手永不切窗”问题。
#[inline]
#[allow(clippy::too_many_arguments)]
fn should_trigger_alt_release_commit(
    vk: u16,
    is_up: bool,
    is_injected: bool,
    extra_info: usize,
    mut phys_mods: u32,
    async_lalt: bool,
    async_ralt: bool,
    qs_open: bool,
    qs_alt_session: bool,
) -> (bool, u32) {
    if !is_up || !(vk == VK_LMENU.0 || vk == VK_RMENU.0 || vk == VK_MENU.0) {
        return (false, phys_mods);
    }
    if is_injected && extra_info == SYNTHETIC_FG_UNLOCK_EXTRA_TAG {
        return (false, phys_mods);
    }
    if is_injected {
        let active = qs_open || qs_alt_session;
        if active && (phys_mods & (PHYS_MOD_LALT | PHYS_MOD_RALT)) == 0 && !async_lalt && !async_ralt
        {
            return (true, phys_mods);
        }
        return (false, phys_mods);
    }
    if (phys_mods & (PHYS_MOD_LALT | PHYS_MOD_RALT)) != 0 && !async_lalt && !async_ralt {
        phys_mods &= !(PHYS_MOD_LALT | PHYS_MOD_RALT | PHYS_MOD_ALTGR_LCTRL);
    }
    let should_commit =
        (phys_mods & (PHYS_MOD_LALT | PHYS_MOD_RALT)) == 0 && (qs_open || qs_alt_session);
    (should_commit, phys_mods)
}

/// Issue #137：低级键盘钩子原生 Alt+Tab 黏滞会话状态快照（纯数据，便于 100% 离线全序列单元测试）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct NativeAltTabSessionState {
    active: bool,
    last_active_time_ms: u32,
}

/// 融合双保险原生会话锁与 QuickSwitch 裁决的单步输出
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HookDispatchOutcome {
    decision: HookQsDecision,
    native_session: NativeAltTabSessionState,
    yielded_to_native_switcher: bool,
}

/// 纯函数：判定当前按键是否为常规 Alt+Tab / Alt+Shift+Tab 按下（排除 Ctrl+Alt+Tab 与 Win+Tab）
#[inline]
fn is_alt_tab_trigger_down(vk: u16, is_down: bool, mods: EffectiveMods) -> bool {
    is_down && vk == VK_TAB.0 && mods.alt && !mods.ctrl && !mods.win
}

/// 纯函数：在单次低级键盘事件分发前，对原生 Alt+Tab 会话状态执行边沿自愈与陈旧态安全复位：
/// 1. 新一轮物理 Alt 按下边沿（按下前物理位图无残留 Alt 位）-> 立即复位，防止此前 UAC/安全桌面吞掉 Alt UP 导致状态卡死；
/// 2. 物理位图、异步键态与 LLKHF_ALTDOWN 均确认 Alt 已彻底抬起且超过宽限窗 -> 自动复位；
/// 3. 若物理 Alt 仍处于按住态（含长按 Alt 键盘自动重复），100% 稳定维持会话锁定绝不误清。
#[inline]
#[allow(clippy::too_many_arguments)]
fn reconcile_native_alt_tab_session_before_dispatch(
    mut state: NativeAltTabSessionState,
    vk: u16,
    is_down: bool,
    is_injected: bool,
    prev_phys_mods: u32,
    phys_mods: u32,
    kb_flags: u32,
    async_lalt: bool,
    async_ralt: bool,
    async_alt: bool,
    now_ms: u32,
) -> NativeAltTabSessionState {
    if !state.active {
        return state;
    }
    let is_alt_vk = vk == VK_LMENU.0 || vk == VK_RMENU.0 || vk == VK_MENU.0;
    if !is_injected
        && is_down
        && is_alt_vk
        && (prev_phys_mods & (PHYS_MOD_LALT | PHYS_MOD_RALT)) == 0
    {
        state.active = false;
        state.last_active_time_ms = 0;
        return state;
    }
    let any_alt_down = (phys_mods & (PHYS_MOD_LALT | PHYS_MOD_RALT)) != 0
        || async_lalt
        || async_ralt
        || async_alt
        || (kb_flags & LLKHF_ALTDOWN.0) != 0;
    if !any_alt_down
        && now_ms.wrapping_sub(state.last_active_time_ms) > NATIVE_ALT_TAB_STALE_HEAL_MS
    {
        state.active = false;
        state.last_active_time_ms = 0;
    }
    state
}

/// 纯函数：判定 Alt 抬起事件是否应当立即复位原生 Alt+Tab 黏滞会话标志：
/// - 物理 Alt 抬起且另一侧物理 Alt 也已松开 -> 立即复位；
/// - 第三方合法改键/外设宏注入的 Alt UP（排除我方前台解锁掩码脉冲）且物理/异步 Alt 均未按住 -> 立即复位；
/// - 若双侧 Alt 中仍有一侧按住 -> 保持会话锁定。
#[inline]
fn should_reset_native_alt_tab_session_on_alt_up(
    vk: u16,
    is_up: bool,
    is_injected: bool,
    extra_info: usize,
    phys_mods: u32,
    async_lalt: bool,
    async_ralt: bool,
) -> bool {
    if !is_up || !(vk == VK_LMENU.0 || vk == VK_RMENU.0 || vk == VK_MENU.0) {
        return false;
    }
    if is_own_synthetic_unlock_event(is_injected, extra_info) {
        return false;
    }
    if is_injected {
        return (phys_mods & (PHYS_MOD_LALT | PHYS_MOD_RALT)) == 0 && !async_lalt && !async_ralt;
    }
    (phys_mods & (PHYS_MOD_LALT | PHYS_MOD_RALT)) == 0
}

/// 纯函数：Issue #137 双保险钩子裁决主入口（串联第一道黏滞透传硬锁 + 第二道原生切换器窗口类守卫）：
/// 1. 静音态（fullscreen_muted / remote_muted）下放行 Alt+Tab 给 Windows 时立即置位 `native_session.active = true`；
/// 2. 只要 `native_session.active == true`（且我方 Quick Switch 未打开），即使宿主随后异步将 `fullscreen_muted`
///    切回 `false`，后续所有 `Tab` / `Shift+Tab` / `Alt+\`` 均 100% 无条件放行给 Windows 原生切换器；
/// 3. 在非静音态首次准备拦截 `Alt+Tab` / `Alt+\`` 启动 Quick Switch 的瞬间，惰性调用 `check_fg_native_switcher`
///    检查当前前台是否为系统原生 Alt+Tab / 多任务视图窗口：一旦命中，立即置位 `native_session.active = true`
///    并降级放行，彻底杜绝任何场景下 Tools3000 速切器与 Windows 原生切换器重叠。
#[inline]
#[allow(clippy::too_many_arguments)]
fn evaluate_quick_switch_hook_step_with_hotkey(
    vk: u16,
    is_down: bool,
    is_up: bool,
    mods: EffectiveMods,
    muted_now: bool,
    qs_enabled: bool,
    same_app_enabled: bool,
    same_app_vk: u16,
    same_app_mods: u32,
    jis_ime_grave_conflict: bool,
    qs_open: bool,
    qs_alt_session_active: bool,
    has_query: bool,
    mut native_session: NativeAltTabSessionState,
    now_ms: u32,
    check_fg_native_switcher: impl FnOnce() -> bool,
) -> HookDispatchOutcome {
    let active_qs = qs_open || qs_alt_session_active;

    if muted_now {
        if !active_qs && is_alt_tab_trigger_down(vk, is_down, mods) {
            native_session.active = true;
            native_session.last_active_time_ms = now_ms;
            return HookDispatchOutcome {
                decision: HookQsDecision::PassThrough,
                native_session,
                yielded_to_native_switcher: true,
            };
        }
        return HookDispatchOutcome {
            decision: HookQsDecision::PassThrough,
            native_session,
            yielded_to_native_switcher: false,
        };
    }

    // 第一道硬锁：本次 Alt 会话已移交 Windows 原生切换器 -> 无条件透传全部后续切换键
    if native_session.active && !active_qs {
        let is_switcher_key = vk == VK_TAB.0 || (same_app_vk != 0 && vk == same_app_vk);
        if is_down && is_switcher_key {
            native_session.last_active_time_ms = now_ms;
        }
        return HookDispatchOutcome {
            decision: HookQsDecision::PassThrough,
            native_session,
            yielded_to_native_switcher: is_switcher_key,
        };
    }

    let decision = decide_quick_switch_hook_action_with_hotkey(
        vk,
        is_down,
        is_up,
        mods,
        qs_enabled,
        same_app_enabled,
        same_app_vk,
        same_app_mods,
        jis_ime_grave_conflict,
        qs_open,
        qs_alt_session_active,
        has_query,
    );

    if !active_qs {
        match decision {
            HookQsDecision::AltTabStep { .. } => {
                // 第二道硬锁：仅在首次准备接管 Alt+Tab / 同应用热键启动 Quick Switch 的瞬间执行微秒级前台类名探测
                if check_fg_native_switcher() {
                    native_session.active = true;
                    native_session.last_active_time_ms = now_ms;
                    return HookDispatchOutcome {
                        decision: HookQsDecision::PassThrough,
                        native_session,
                        yielded_to_native_switcher: true,
                    };
                }
            }
            HookQsDecision::PassThrough if is_alt_tab_trigger_down(vk, is_down, mods) => {
                // 例如仅启用同应用切窗、未启用替换 Alt+Tab：Alt+Tab 放行给系统后同步锁定本次原生会话，
                // 防止用户在原生切换器打开期间误触同应用切窗叠出 Tools3000 窗口
                native_session.active = true;
                native_session.last_active_time_ms = now_ms;
                return HookDispatchOutcome {
                    decision: HookQsDecision::PassThrough,
                    native_session,
                    yielded_to_native_switcher: true,
                };
            }
            _ => {}
        }
    }

    HookDispatchOutcome {
        decision,
        native_session,
        yielded_to_native_switcher: false,
    }
}

#[cfg(test)]
#[inline]
#[allow(clippy::too_many_arguments)]
fn evaluate_quick_switch_hook_step(
    vk: u16,
    is_down: bool,
    is_up: bool,
    mods: EffectiveMods,
    muted_now: bool,
    qs_enabled: bool,
    same_app_enabled: bool,
    jis_ime_grave_conflict: bool,
    qs_open: bool,
    qs_alt_session_active: bool,
    has_query: bool,
    native_session: NativeAltTabSessionState,
    now_ms: u32,
    check_fg_native_switcher: impl FnOnce() -> bool,
) -> HookDispatchOutcome {
    evaluate_quick_switch_hook_step_with_hotkey(
        vk,
        is_down,
        is_up,
        mods,
        muted_now,
        qs_enabled,
        same_app_enabled,
        VK_OEM_3.0,
        SAME_APP_MOD_ALT,
        jis_ime_grave_conflict,
        qs_open,
        qs_alt_session_active,
        has_query,
        native_session,
        now_ms,
        check_fg_native_switcher,
    )
}

#[inline]
fn reset_native_alt_tab_session() {
    HOOK_NATIVE_ALT_TAB_SESSION.store(false, Ordering::Release);
    HOOK_NATIVE_ALT_TAB_LAST_TIME.store(0, Ordering::Release);
}

#[inline]
fn clear_hook_phys_mods() {
    HOOK_PHYS_MODS.store(0, Ordering::Release);
    HOOK_LAST_LALT_DOWN_TIME.store(0, Ordering::Release);
    HOOK_LAST_RALT_DOWN_TIME.store(0, Ordering::Release);
    HOOK_LAST_LCTRL_DOWN_TIME.store(0, Ordering::Release);
    HOOK_LAST_LCTRL_SCAN.store(0, Ordering::Release);
    HOOK_LAST_RCTRL_DOWN_TIME.store(0, Ordering::Release);
    HOOK_LAST_WIN_DOWN_TIME.store(0, Ordering::Release);
    HOOK_LAST_SHIFT_DOWN_TIME.store(0, Ordering::Release);
    HOOK_QS_ALT_SESSION_ACTIVE.store(false, Ordering::Release);
    HOOK_QS_ALT_SESSION_START_TIME.store(0, Ordering::Release);
    reset_native_alt_tab_session();
    HOOK_ALT_MENU_MASK_ARMED.store(false, Ordering::Release);
    HOOK_ALT_MENU_MASK_MOUSE_PENDING.store(false, Ordering::Release);
    HOOK_SWALLOW_TAB_UP.store(false, Ordering::Release);
    HOOK_SWALLOW_SAME_APP_UP_VK.store(0, Ordering::Release);
    HOOK_SWALLOW_QS_UP_VK.store(0, Ordering::Release);
}

const ALT_DRAG_EVT_BEGIN_MOVE: usize = 1;
const ALT_DRAG_EVT_BEGIN_RESIZE: usize = 2;
const ALT_DRAG_EVT_MOVE_TICK: usize = 3;
const ALT_DRAG_EVT_END: usize = 4;

fn pack_point_i64(x: i32, y: i32) -> i64 {
    ((x as u32 as u64) | ((y as u32 as u64) << 32)) as i64
}

fn unpack_point_i64(v: i64) -> (i32, i32) {
    let u = v as u64;
    ((u & 0xFFFF_FFFF) as u32 as i32, (u >> 32) as u32 as i32)
}

#[inline]
fn async_key_down(vk: u16) -> bool {
    unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 }
}

unsafe extern "system" fn low_level_keyboard_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT { unsafe {
    if code >= 0 && lparam.0 != 0 {
        let ctrl_raw = HOOK_CONTROL_HWND.load(Ordering::Acquire);
        if ctrl_raw != 0 {
            let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
            let msg = wparam.0 as u32;
            let vk = kb.vkCode as u16;
            let ctrl_hwnd = HWND(ctrl_raw as *mut c_void);

            let is_down = msg == WM_SYSKEYDOWN || msg == WM_KEYDOWN;
            let is_up = msg == WM_SYSKEYUP || msg == WM_KEYUP;
            let is_injected = (kb.flags.0 & LLKHF_INJECTED.0) != 0;

            // 我方自身合成的前台破锁 / 菜单抑制脉冲（带 SYNTHETIC_FG_UNLOCK_EXTRA_TAG）：
            // 入口首行零重入直通，绝不污染物理修饰键位图，并在 LAlt UP 通过时推进排空屏障序列号。
            if is_own_synthetic_unlock_event(is_injected, kb.dwExtraInfo) {
                if is_up && vk == VK_LMENU.0 {
                    HOOK_SYNTHETIC_UNLOCK_UP_SEQ.fetch_add(1, Ordering::Release);
                }
                if is_hook_diag_watched_vk(vk) {
                    record_hook_diag(
                        vk,
                        msg,
                        kb.flags.0,
                        HOOK_PHYS_MODS.load(Ordering::Acquire),
                        async_key_down(VK_LMENU.0),
                        async_key_down(VK_RMENU.0),
                        async_key_down(VK_LCONTROL.0),
                        async_key_down(VK_RCONTROL.0),
                        async_key_down(VK_SHIFT.0),
                        async_key_down(VK_LWIN.0) || async_key_down(VK_RWIN.0),
                        HOOK_MUTED.load(Ordering::Acquire),
                        QUICK_SWITCH_IS_OPEN.load(Ordering::Acquire),
                        HOOK_QS_ALT_SESSION_ACTIVE.load(Ordering::Acquire),
                        HOOK_QUICK_SWITCH_ENABLED.load(Ordering::Acquire),
                        0,
                        kb.time,
                    );
                }
                return CallNextHookEx(None, code, wparam, lparam);
            }

            // 入口第一时间无锁维护物理修饰键位图（忽略注入键，杜绝外部 SendInput 污染真实物理按键状态）
            let prev_phys_mods = HOOK_PHYS_MODS.load(Ordering::Acquire);
            let (mut phys_mods, next_lctrl_time, next_lctrl_scan) = update_phys_mods_state(
                prev_phys_mods,
                HOOK_LAST_LCTRL_DOWN_TIME.load(Ordering::Acquire),
                HOOK_LAST_LCTRL_SCAN.load(Ordering::Acquire),
                vk,
                kb.scanCode,
                kb.flags.0,
                kb.time,
                is_down,
                is_up,
            );
            if !is_injected && is_down {
                if (prev_phys_mods & (PHYS_MOD_LALT | PHYS_MOD_RALT)) == 0
                    && (vk == VK_LMENU.0 || vk == VK_RMENU.0 || vk == VK_MENU.0)
                {
                    // 新一轮物理 Alt 按下边沿自愈清零陈旧掩码武装位，免疫 UAC/安全桌面偶发丢 Alt UP
                    HOOK_ALT_MENU_MASK_ARMED.store(false, Ordering::Release);
                    HOOK_ALT_MENU_MASK_MOUSE_PENDING.store(false, Ordering::Release);
                }
                if vk == VK_LMENU.0 {
                    HOOK_LAST_LALT_DOWN_TIME.store(kb.time, Ordering::Release);
                } else if vk == VK_RMENU.0 {
                    HOOK_LAST_RALT_DOWN_TIME.store(kb.time, Ordering::Release);
                } else if vk == VK_MENU.0 {
                    if (kb.flags.0 & LLKHF_EXTENDED.0) != 0 {
                        HOOK_LAST_RALT_DOWN_TIME.store(kb.time, Ordering::Release);
                    } else {
                        HOOK_LAST_LALT_DOWN_TIME.store(kb.time, Ordering::Release);
                    }
                } else if vk == VK_RCONTROL.0 {
                    HOOK_LAST_RCTRL_DOWN_TIME.store(kb.time, Ordering::Release);
                } else if vk == VK_LWIN.0 || vk == VK_RWIN.0 {
                    HOOK_LAST_WIN_DOWN_TIME.store(kb.time, Ordering::Release);
                } else if vk == VK_LSHIFT.0 || vk == VK_RSHIFT.0 || vk == VK_SHIFT.0 {
                    HOOK_LAST_SHIFT_DOWN_TIME.store(kb.time, Ordering::Release);
                }
            }

            let async_lalt = async_key_down(VK_LMENU.0);
            let async_ralt = async_key_down(VK_RMENU.0);
            let async_alt = async_lalt || async_ralt || async_key_down(VK_MENU.0);
            let async_lctrl = async_key_down(VK_LCONTROL.0);
            let async_rctrl = async_key_down(VK_RCONTROL.0);
            let async_shift = async_key_down(VK_SHIFT.0);
            let async_win = async_key_down(VK_LWIN.0) || async_key_down(VK_RWIN.0);

            // 物理 Alt 确认处于按下态时刷新最近存活时间戳，确保长按 Alt 超过 250ms 时仍免疫瞬态假 Alt UP 脉冲
            if async_lalt {
                HOOK_LAST_LALT_DOWN_TIME.store(kb.time, Ordering::Release);
            }
            if async_ralt {
                HOOK_LAST_RALT_DOWN_TIME.store(kb.time, Ordering::Release);
            }

            // 陈旧修饰键位图自动自愈（常规 60ms；活跃 Alt+Tab 会话双侧物理 Alt 均抬起超 250ms 强制自愈并收尾会话）
            let mut qs_alt_session_now = HOOK_QS_ALT_SESSION_ACTIVE.load(Ordering::Acquire);
            let last_lalt_time = HOOK_LAST_LALT_DOWN_TIME.load(Ordering::Acquire);
            let last_ralt_time = HOOK_LAST_RALT_DOWN_TIME.load(Ordering::Acquire);
            let phys_mods_before_heal = phys_mods;
            phys_mods = heal_stale_phys_mods(
                phys_mods,
                kb.time,
                last_lalt_time,
                last_ralt_time,
                next_lctrl_time,
                HOOK_LAST_RCTRL_DOWN_TIME.load(Ordering::Acquire),
                HOOK_LAST_WIN_DOWN_TIME.load(Ordering::Acquire),
                HOOK_LAST_SHIFT_DOWN_TIME.load(Ordering::Acquire),
                async_lalt,
                async_ralt,
                async_lctrl,
                async_rctrl,
                async_shift,
                async_win,
                qs_alt_session_now,
            );
            HOOK_PHYS_MODS.store(phys_mods, Ordering::Release);
            HOOK_LAST_LCTRL_DOWN_TIME.store(next_lctrl_time, Ordering::Release);
            HOOK_LAST_LCTRL_SCAN.store(next_lctrl_scan, Ordering::Release);

            if should_force_end_stale_qs_alt_session(
                qs_alt_session_now,
                phys_mods_before_heal,
                phys_mods,
                async_lalt,
                async_ralt,
                kb.time,
                last_lalt_time,
                last_ralt_time,
                HOOK_QS_ALT_SESSION_START_TIME.load(Ordering::Acquire),
            ) {
                HOOK_QS_ALT_SESSION_ACTIVE.store(false, Ordering::Release);
                HOOK_QS_ALT_SESSION_START_TIME.store(0, Ordering::Release);
                HOOK_ALT_MENU_MASK_ARMED.store(false, Ordering::Release);
                HOOK_ALT_MENU_MASK_MOUSE_PENDING.store(false, Ordering::Release);
                HOOK_SWALLOW_TAB_UP.store(false, Ordering::Release);
                HOOK_SWALLOW_SAME_APP_UP_VK.store(0, Ordering::Release);
                qs_alt_session_now = false;
                let _ = PostMessageW(
                    Some(ctrl_hwnd),
                    WM_WK_INTERNAL_ALT_RELEASED,
                    WPARAM(0),
                    LPARAM(0),
                );
            }

            let muted_now = HOOK_MUTED.load(Ordering::Acquire);
            let qs_open_now = QUICK_SWITCH_IS_OPEN.load(Ordering::Acquire);
            let qs_enabled_now = HOOK_QUICK_SWITCH_ENABLED.load(Ordering::Acquire);

            // Issue #137：读取并对账原生 Alt+Tab 会话级黏滞态（新 Alt 边沿复位 / UAC 丢键后陈旧态自愈）
            let native_session_before = reconcile_native_alt_tab_session_before_dispatch(
                NativeAltTabSessionState {
                    active: HOOK_NATIVE_ALT_TAB_SESSION.load(Ordering::Acquire),
                    last_active_time_ms: HOOK_NATIVE_ALT_TAB_LAST_TIME.load(Ordering::Acquire),
                },
                vk,
                is_down,
                is_injected,
                prev_phys_mods,
                phys_mods,
                kb.flags.0,
                async_lalt,
                async_ralt,
                async_alt,
                kb.time,
            );

            // 配对按键抬起吞噬（防止系统或后台软件收到孤立 Tab / 同应用热键 / 1-9 / 字母抬起事件）
            if is_up {
                if vk == VK_TAB.0 && HOOK_SWALLOW_TAB_UP.swap(false, Ordering::AcqRel) {
                    record_hook_diag(
                        vk, msg, kb.flags.0, phys_mods, async_lalt, async_ralt, async_lctrl,
                        async_rctrl, async_shift, async_win, muted_now, qs_open_now,
                        qs_alt_session_now, qs_enabled_now, 4, kb.time,
                    );
                    return LRESULT(1);
                }
                let swallow_same_app_vk = HOOK_SWALLOW_SAME_APP_UP_VK.load(Ordering::Acquire);
                if swallow_same_app_vk != 0 && swallow_same_app_vk == vk as u32 {
                    HOOK_SWALLOW_SAME_APP_UP_VK.store(0, Ordering::Release);
                    record_hook_diag(
                        vk, msg, kb.flags.0, phys_mods, async_lalt, async_ralt, async_lctrl,
                        async_rctrl, async_shift, async_win, muted_now, qs_open_now,
                        qs_alt_session_now, qs_enabled_now, 4, kb.time,
                    );
                    return LRESULT(1);
                }
                let swallow_vk = HOOK_SWALLOW_QS_UP_VK.load(Ordering::Acquire);
                if swallow_vk != 0 && swallow_vk == vk as u32 {
                    HOOK_SWALLOW_QS_UP_VK.store(0, Ordering::Release);
                    return LRESULT(1);
                }
            }

            let mods = resolve_effective_mods(
                phys_mods,
                kb.flags.0,
                msg,
                async_alt,
                async_lctrl,
                async_rctrl,
                async_shift,
                async_win,
            );
            let qs_open = qs_open_now;
            let qs_alt_session = qs_alt_session_now;
            let same_app_enabled_now = HOOK_SAME_APP_SWITCH_ENABLED.load(Ordering::Acquire);
            let same_app_vk_now = HOOK_SAME_APP_VK.load(Ordering::Acquire) as u16;
            let same_app_mods_now = HOOK_SAME_APP_MODS.load(Ordering::Acquire);
            // 仅在非静音、非原生切换器会话且动态同应用热键配置为默认 Alt+` 并真正命中时查询前台线程键盘布局，零额外热路径开销：
            // 避免在 JIS 键盘 / 101+日语 IME 下劫持系统 `Alt+半角/全角` 输入法切换热键。
            let jis_ime_grave_conflict = if !muted_now
                && !native_session_before.active
                && is_down
                && same_app_enabled_now
                && same_app_vk_now == VK_OEM_3.0
                && same_app_mods_now == SAME_APP_MOD_ALT
                && vk == VK_OEM_3.0
                && mods.alt
                && !mods.ctrl
                && !mods.win
            {
                let fg = GetForegroundWindow();
                let fg_tid = if !fg.0.is_null() {
                    GetWindowThreadProcessId(fg, None)
                } else {
                    0
                };
                let hkl = GetKeyboardLayout(fg_tid);
                crate::features::quick_switch::is_jis_hankaku_zenkaku_conflict(
                    vk,
                    kb.scanCode,
                    hkl.0 as isize,
                )
            } else {
                false
            };

            let step = evaluate_quick_switch_hook_step_with_hotkey(
                vk,
                is_down,
                is_up,
                mods,
                muted_now,
                qs_enabled_now,
                same_app_enabled_now,
                same_app_vk_now,
                same_app_mods_now,
                jis_ime_grave_conflict,
                qs_open,
                qs_alt_session,
                QUICK_SWITCH_HAS_QUERY.load(Ordering::Acquire),
                native_session_before,
                kb.time,
                crate::core::win_utils::is_foreground_windows_native_task_switcher,
            );
            HOOK_NATIVE_ALT_TAB_SESSION.store(step.native_session.active, Ordering::Release);
            HOOK_NATIVE_ALT_TAB_LAST_TIME
                .store(step.native_session.last_active_time_ms, Ordering::Release);
            // 若刚进入原生 Alt+Tab 黏滞会话且物理 Alt 位图因先前切静音清空而为空，按当前真实异步态回填，
            // 防止持续按住 Alt 500ms 后键盘自动重复事件被误判为新一轮 Alt 按下边沿而提前清除锁定。
            if step.native_session.active
                && !native_session_before.active
                && (phys_mods & (PHYS_MOD_LALT | PHYS_MOD_RALT)) == 0
            {
                let mut backfilled = phys_mods;
                if async_lalt {
                    backfilled |= PHYS_MOD_LALT;
                    HOOK_LAST_LALT_DOWN_TIME.store(kb.time, Ordering::Release);
                }
                if async_ralt {
                    backfilled |= PHYS_MOD_RALT;
                    HOOK_LAST_RALT_DOWN_TIME.store(kb.time, Ordering::Release);
                }
                if backfilled != phys_mods {
                    phys_mods = backfilled;
                    HOOK_PHYS_MODS.store(phys_mods, Ordering::Release);
                }
            }

            match step.decision {
                HookQsDecision::SwallowOnly => {
                    record_hook_diag(
                        vk, msg, kb.flags.0, phys_mods, async_lalt, async_ralt, async_lctrl,
                        async_rctrl, async_shift, async_win, muted_now, qs_open,
                        qs_alt_session, qs_enabled_now, 1, kb.time,
                    );
                    return LRESULT(1);
                }
                HookQsDecision::AltTabStep { reverse, same_app } => {
                    // 仅当本次步进含 Alt 修饰键时激活 Alt 松手提交会话，防止非 Alt 自定义 sameAppHotkey（如 Ctrl+F1）挂起等待 Alt UP
                    if mods.alt {
                        HOOK_QS_ALT_SESSION_ACTIVE.store(true, Ordering::Release);
                        HOOK_QS_ALT_SESSION_START_TIME.store(kb.time, Ordering::Release);
                        // 0 延迟原子通知宿主：本次 Alt 已参与组合键，立即熔断 Double+Alt 并保护 QuickSwitch 活跃期
                        crate::core::input_coherence::notify_alt_combo_consumed();
                        crate::core::input_coherence::set_quick_switch_flags(true, false);
                        // Issue #86: 首次吞噬 Tab/` 时由钩子线程同步零延迟发射 0xE8 菜单/WinUI 3 KeyTips 抑制掩码，
                        // 同时覆盖物理键盘与第三方鼠标侧键/宏/改键器发起的 Alt+Tab，从物理时序上保证 0xE8 严格早于任何 Alt UP！
                        if !HOOK_ALT_MENU_MASK_ARMED.swap(true, Ordering::AcqRel) {
                            try_send_alt_menu_suppress_mask_for_current_fg();
                        }
                    }
                    if same_app {
                        HOOK_SWALLOW_SAME_APP_UP_VK.store(vk as u32, Ordering::Release);
                    } else {
                        HOOK_SWALLOW_TAB_UP.store(true, Ordering::Release);
                    }
                    record_hook_diag(
                        vk, msg, kb.flags.0, phys_mods, async_lalt, async_ralt, async_lctrl,
                        async_rctrl, async_shift, async_win, muted_now, qs_open, mods.alt,
                        qs_enabled_now, 2, kb.time,
                    );
                    let _ = PostMessageW(
                        Some(ctrl_hwnd),
                        WM_WK_INTERNAL_ALT_TAB,
                        WPARAM(if reverse { 1usize } else { 0usize }),
                        LPARAM(if same_app { 1 } else { 0 }),
                    );
                    return LRESULT(1);
                }
                HookQsDecision::QuickSwitchKey {
                    vk: target_vk,
                    mod_mask,
                } => {
                    if (mod_mask & 1) != 0 {
                        crate::core::input_coherence::notify_alt_combo_consumed();
                        if !HOOK_ALT_MENU_MASK_ARMED.swap(true, Ordering::AcqRel) {
                            try_send_alt_menu_suppress_mask_for_current_fg();
                        }
                    }
                    if target_vk == VK_TAB.0 {
                        HOOK_SWALLOW_TAB_UP.store(true, Ordering::Release);
                    } else {
                        HOOK_SWALLOW_QS_UP_VK.store(target_vk as u32, Ordering::Release);
                    }
                    record_hook_diag(
                        vk, msg, kb.flags.0, phys_mods, async_lalt, async_ralt, async_lctrl,
                        async_rctrl, async_shift, async_win, muted_now, qs_open,
                        qs_alt_session, qs_enabled_now, 3, kb.time,
                    );
                    let _ = PostMessageW(
                        Some(ctrl_hwnd),
                        WM_WK_INTERNAL_QS_KEY,
                        WPARAM(target_vk as usize),
                        LPARAM(mod_mask),
                    );
                    return LRESULT(1);
                }
                HookQsDecision::PassThrough => {}
            }

            // Alt 键全部抬起时通知 QuickSwitch 提交切换，并立即复位原生 Alt+Tab 黏滞会话标志：
            // 严格过滤我方自身前台破锁掩码脉冲 (SYNTHETIC_FG_UNLOCK_EXTRA_TAG)，同时兼容第三方改键器/外设宏注入的合法 Alt UP，
            // 并借助 HOOK_QS_ALT_SESSION_ACTIVE 消除开窗未完期间极速松开 Alt 漏发提交事件的竞态。
            let qs_open_for_up = QUICK_SWITCH_IS_OPEN.load(Ordering::Acquire);
            let qs_alt_session_for_up = HOOK_QS_ALT_SESSION_ACTIVE.load(Ordering::Acquire);
            let (trigger_alt_release, next_phys_mods) = should_trigger_alt_release_commit(
                vk,
                is_up,
                is_injected,
                kb.dwExtraInfo,
                phys_mods,
                async_lalt,
                async_ralt,
                qs_open_for_up,
                qs_alt_session_for_up,
            );
            if next_phys_mods != phys_mods {
                phys_mods = next_phys_mods;
                HOOK_PHYS_MODS.store(phys_mods, Ordering::Release);
            }
            if should_reset_native_alt_tab_session_on_alt_up(
                vk,
                is_up,
                is_injected,
                kb.dwExtraInfo,
                phys_mods,
                async_lalt,
                async_ralt,
            ) {
                reset_native_alt_tab_session();
            }
            // 物理 Alt 全部抬起或合法第三方改键/外设宏 Alt+Tab 提交释放时清零掩码武装态；
            // 若存在鼠标钩子消费的 Alt+Drag/滚轮或尚未补掩码的速切提交，在 CallNextHookEx 放行 Alt UP 前零延迟补发 0xE8！
            let is_alt_up_vk =
                is_up && (vk == VK_LMENU.0 || vk == VK_RMENU.0 || vk == VK_MENU.0);
            let phys_all_alt_released =
                !is_injected && is_alt_up_vk && (phys_mods & (PHYS_MOD_LALT | PHYS_MOD_RALT)) == 0;
            if phys_all_alt_released || (is_alt_up_vk && trigger_alt_release) {
                let already_masked = HOOK_ALT_MENU_MASK_ARMED.swap(false, Ordering::AcqRel);
                let mouse_pending = HOOK_ALT_MENU_MASK_MOUSE_PENDING.swap(false, Ordering::AcqRel);
                if should_send_alt_up_fallback_mask(
                    already_masked,
                    mouse_pending,
                    trigger_alt_release,
                ) {
                    try_send_alt_menu_suppress_mask_for_current_fg();
                }
            }
            if trigger_alt_release {
                HOOK_QS_ALT_SESSION_ACTIVE.store(false, Ordering::Release);
                HOOK_QS_ALT_SESSION_START_TIME.store(0, Ordering::Release);
                record_hook_diag(
                    vk, msg, kb.flags.0, phys_mods, async_lalt, async_ralt, async_lctrl,
                    async_rctrl, async_shift, async_win, muted_now, qs_open_for_up, false,
                    qs_enabled_now, 5, kb.time,
                );
                let _ = PostMessageW(
                    Some(ctrl_hwnd),
                    WM_WK_INTERNAL_ALT_RELEASED,
                    WPARAM(0),
                    LPARAM(0),
                );
            } else {
                let pass_dec = if step.yielded_to_native_switcher {
                    7
                } else if muted_now {
                    6
                } else {
                    0
                };
                record_hook_diag(
                    vk, msg, kb.flags.0, phys_mods, async_lalt, async_ralt, async_lctrl,
                    async_rctrl, async_shift, async_win, muted_now, qs_open_for_up,
                    qs_alt_session_for_up, qs_enabled_now, pass_dec, kb.time,
                );
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}}

/// 纯函数：判定低级鼠标钩子是否应拦截当前 WM_MOUSEWHEEL 用于磁吸分屏滚轮切布局。
/// 仅当吸附浮层当前可见、滚轮切布局开关开启、当前存在 >= 2 个非空布局且不与 Alt+滚轮透明度冲突时返回步进方向 (+1/-1)，
/// 其余一切场景返回 None 以 100% 透传原生滚轮事件零干扰。
#[inline]
fn should_intercept_snap_wheel(
    overlay_visible: bool,
    wheel_switch_enabled: bool,
    has_multiple_layouts: bool,
    alt_down: bool,
    opacity_wheel_enabled: bool,
    wheel_delta: i16,
) -> Option<i32> {
    if !overlay_visible || !wheel_switch_enabled || !has_multiple_layouts {
        return None;
    }
    if alt_down && opacity_wheel_enabled {
        return None;
    }
    snap_wheel_step_from_delta(wheel_delta)
}

#[inline]
fn is_tools3000_interactive_overlay_class(class_name: &str) -> bool {
    matches!(
        class_name,
        "Tools3000_CaptureOverlay"
            | "Tools3000_ScrollCaptureOverlay"
            | "Tools3000_PinWindow"
            | "Tools3000_PinZoomStage"
            | "Tools3000_PinFloatingBarWindow"
            | "Tools3000_PinNotePopup"
            | "Tools3000_SpotlightOverlay"
            | "Tools3000_ScreenAnnotatorOverlay"
            | "Tools3000_CollageEditor"
    )
}

#[inline]
fn should_intercept_opacity_wheel(
    alt_down: bool,
    msg: u32,
    opacity_wheel_enabled: bool,
    over_tools3000_overlay: bool,
) -> bool {
    alt_down && msg == WM_MOUSEWHEEL && opacity_wheel_enabled && !over_tools3000_overlay
}

#[inline]
fn should_arm_alt_menu_mask_on_overlay_wheel(alt_down: bool, msg: u32, over_tools3000_overlay: bool) -> bool {
    alt_down && msg == WM_MOUSEWHEEL && over_tools3000_overlay
}

unsafe fn is_tools3000_interactive_overlay_at(pt: windows::Win32::Foundation::POINT) -> bool { unsafe {
    use windows::Win32::UI::WindowsAndMessaging::{GetAncestor, GetClassNameW, WindowFromPoint, GA_ROOT};
    let raw = WindowFromPoint(pt);
    if raw.0.is_null() {
        return false;
    }
    let root = GetAncestor(raw, GA_ROOT);
    let target = if !root.0.is_null() { root } else { raw };
    let mut buf = [0u16; 96];
    let len = GetClassNameW(target, &mut buf);
    if len <= 0 {
        return false;
    }
    let cls = String::from_utf16_lossy(&buf[..len as usize]);
    is_tools3000_interactive_overlay_class(&cls)
}}

unsafe extern "system" fn low_level_mouse_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT { unsafe {
    if code >= 0 && lparam.0 != 0 && !HOOK_MUTED.load(Ordering::Acquire) {
        let ctrl_raw = HOOK_CONTROL_HWND.load(Ordering::Acquire);
        if ctrl_raw != 0 {
            let ms = &*(lparam.0 as *const MSLLHOOKSTRUCT);
            let msg = wparam.0 as u32;
            let ctrl_hwnd = HWND(ctrl_raw as *mut c_void);
            let drag_state = HOOK_ALT_DRAG_ACTIVE.load(Ordering::Acquire);

            // 1. Alt+Drag 进行中的移动合并与抬起结束
            if drag_state != 0 {
                match msg {
                    WM_MOUSEMOVE => {
                        ALT_DRAG_LATEST_PT
                            .store(pack_point_i64(ms.pt.x, ms.pt.y), Ordering::Release);
                        if !ALT_DRAG_MOVE_PENDING.swap(true, Ordering::AcqRel) {
                            let _ = PostMessageW(
                                Some(ctrl_hwnd),
                                WM_WK_INTERNAL_ALT_DRAG_EVENT,
                                WPARAM(ALT_DRAG_EVT_MOVE_TICK),
                                LPARAM(0),
                            );
                        }
                        return CallNextHookEx(None, code, wparam, lparam);
                    }
                    WM_LBUTTONUP if drag_state == 1 => {
                        HOOK_ALT_DRAG_ACTIVE.store(0, Ordering::Release);
                        let _ = PostMessageW(
                            Some(ctrl_hwnd),
                            WM_WK_INTERNAL_ALT_DRAG_EVENT,
                            WPARAM(ALT_DRAG_EVT_END),
                            LPARAM(0),
                        );
                        return LRESULT(1);
                    }
                    WM_RBUTTONUP if drag_state == 2 => {
                        HOOK_ALT_DRAG_ACTIVE.store(0, Ordering::Release);
                        let _ = PostMessageW(
                            Some(ctrl_hwnd),
                            WM_WK_INTERNAL_ALT_DRAG_EVENT,
                            WPARAM(ALT_DRAG_EVT_END),
                            LPARAM(0),
                        );
                        return LRESULT(1);
                    }
                    _ => {}
                }
            }

            let qs_open_mouse = QUICK_SWITCH_IS_OPEN.load(Ordering::Acquire);
            // 1.5 QuickSwitch 零抢焦模式打开期间：异步通知主线程检测面板外点击取消（绝不吞噬点击事件，保证面板内点选与外部点击均正常）
            if qs_open_mouse && drag_state == 0 && (msg == WM_LBUTTONDOWN || msg == WM_RBUTTONDOWN)
            {
                let _ = PostMessageW(
                    Some(ctrl_hwnd),
                    WM_WK_INTERNAL_QS_OUTSIDE_CLICK,
                    WPARAM(ms.pt.x as u32 as usize),
                    LPARAM(ms.pt.y as isize),
                );
            }

            let alt_down = async_key_down(VK_MENU.0);
            let drag_mod_ok = alt_down
                && (!HOOK_ALT_DRAG_REQUIRE_CTRL.load(Ordering::Acquire)
                    || async_key_down(VK_CONTROL.0));

            // 2. Alt+左键 / Alt+右键（或 Ctrl+Alt）发起拖动或缩放
            //    QuickSwitch、原生 Alt+Tab 或光标位于 Tools3000 自有交互浮层（截屏/贴图/电影放大/屏幕画图/拼图工作台）上方时自动避让，
            //    彻底杜绝 Alt+Drag 劫持截屏 Alt+点击横向长截图、贴图原地标注平移 (#155) 与电影放大画圈 (#164)。
            if !qs_open_mouse
                && !HOOK_NATIVE_ALT_TAB_SESSION.load(Ordering::Acquire)
                && drag_mod_ok
                && HOOK_ALT_DRAG_ENABLED.load(Ordering::Acquire)
                && (msg == WM_LBUTTONDOWN || msg == WM_RBUTTONDOWN)
                && !crate::core::input_coherence::is_capture_active()
                && !is_tools3000_interactive_overlay_at(ms.pt)
            {
                if msg == WM_LBUTTONDOWN {
                    crate::core::input_coherence::notify_alt_combo_consumed();
                    HOOK_ALT_MENU_MASK_MOUSE_PENDING.store(true, Ordering::Release);
                    ALT_DRAG_LATEST_PT.store(pack_point_i64(ms.pt.x, ms.pt.y), Ordering::Release);
                    HOOK_ALT_DRAG_ACTIVE.store(1, Ordering::Release);
                    let _ = PostMessageW(
                        Some(ctrl_hwnd),
                        WM_WK_INTERNAL_ALT_DRAG_EVENT,
                        WPARAM(ALT_DRAG_EVT_BEGIN_MOVE),
                        LPARAM(0),
                    );
                    return LRESULT(1);
                }
                if msg == WM_RBUTTONDOWN {
                    crate::core::input_coherence::notify_alt_combo_consumed();
                    HOOK_ALT_MENU_MASK_MOUSE_PENDING.store(true, Ordering::Release);
                    ALT_DRAG_LATEST_PT.store(pack_point_i64(ms.pt.x, ms.pt.y), Ordering::Release);
                    HOOK_ALT_DRAG_ACTIVE.store(2, Ordering::Release);
                    let _ = PostMessageW(
                        Some(ctrl_hwnd),
                        WM_WK_INTERNAL_ALT_DRAG_EVENT,
                        WPARAM(ALT_DRAG_EVT_BEGIN_RESIZE),
                        LPARAM(0),
                    );
                    return LRESULT(1);
                }
            }

            // 3. Alt+滚轮 调节鼠标下方窗口透明度（光标位于 Tools3000 贴图/缩放舞台/截屏等自有交互浮层上方时自动避让，
            //    且同步武装 0xE8 菜单抑制掩码，防松开 Alt 时误触发外部前台窗口菜单栏或 WinUI3 KeyTips，#393）
            let opacity_wheel_enabled = HOOK_OPACITY_WHEEL_ENABLED.load(Ordering::Acquire);
            if alt_down && msg == WM_MOUSEWHEEL {
                let over_overlay = crate::core::input_coherence::is_capture_active()
                    || is_tools3000_interactive_overlay_at(ms.pt);
                if should_arm_alt_menu_mask_on_overlay_wheel(alt_down, msg, over_overlay) {
                    crate::core::input_coherence::notify_alt_combo_consumed();
                    HOOK_ALT_MENU_MASK_MOUSE_PENDING.store(true, Ordering::Release);
                } else if should_intercept_opacity_wheel(alt_down, msg, opacity_wheel_enabled, false) {
                    crate::core::input_coherence::notify_alt_combo_consumed();
                    HOOK_ALT_MENU_MASK_MOUSE_PENDING.store(true, Ordering::Release);
                    let delta = ((ms.mouseData >> 16) & 0xFFFF) as i16 as isize;
                    let _ = PostMessageW(Some(ctrl_hwnd), WM_WK_INTERNAL_OPACITY_WHEEL, WPARAM(0), LPARAM(delta));
                    return LRESULT(1);
                }
            }

            // 3.5 SnapZones 拖拽吸附浮层激活时滚轮即时切换当前显示器分屏布局（未激活或可用非空布局 < 2 时 100% 透传原生滚轮）
            if msg == WM_MOUSEWHEEL {
                let wheel_delta = ((ms.mouseData >> 16) & 0xFFFF) as i16;
                if let Some(step) = should_intercept_snap_wheel(
                    HOOK_SNAP_OVERLAY_VISIBLE.load(Ordering::Acquire),
                    HOOK_SNAP_WHEEL_SWITCH_ENABLED.load(Ordering::Acquire),
                    HOOK_SNAP_HAS_MULTIPLE_LAYOUTS.load(Ordering::Acquire),
                    alt_down,
                    opacity_wheel_enabled,
                    wheel_delta,
                ) {
                    let _ = PostMessageW(
                        Some(ctrl_hwnd),
                        WM_WK_INTERNAL_SNAP_CYCLE_LAYOUT,
                        WPARAM(0),
                        LPARAM(step as isize),
                    );
                    return LRESULT(1);
                }
            }

            // 4. SnapZones 拖拽中右键切换分屏叠加层（同步吞掉配对 WM_RBUTTONUP，防弹出系统标题栏菜单）
            if msg == WM_RBUTTONUP && HOOK_SNAP_SWALLOW_RBUTTONUP.swap(false, Ordering::AcqRel) {
                return LRESULT(1);
            }
            if msg == WM_RBUTTONDOWN
                && HOOK_SNAP_RCLICK_ENABLED.load(Ordering::Acquire)
                && HOOK_SNAP_DRAGGING.load(Ordering::Acquire)
            {
                HOOK_SNAP_SWALLOW_RBUTTONUP.store(true, Ordering::Release);
                let _ = PostMessageW(
                    Some(ctrl_hwnd),
                    WM_WK_INTERNAL_SNAP_RIGHT_CLICK,
                    WPARAM(0),
                    LPARAM(0),
                );
                return LRESULT(1);
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}}

// ─────────────────────────────────────────────────────────────────────────────
// 1.5 独立永不阻塞低级输入钩子线程 (Tools3000-InputHooks)
//     将 WH_KEYBOARD_LL / WH_MOUSE_LL 与主线程图标提取、磁盘读写、D2D 渲染彻底物理隔离，
//     保证钩子回调恒定 < 0.01ms，100% 根治 Windows 300ms LowLevelHooksTimeout 超时漏拦截原生 Alt+Tab！
// ─────────────────────────────────────────────────────────────────────────────

struct InputHookWorker {
    thread_id: u32,
    join_handle: Option<JoinHandle<()>>,
}

impl InputHookWorker {
    fn spawn() -> Option<Self> {
        let (tx, rx) = mpsc::sync_channel::<u32>(1);
        let handle = thread::Builder::new()
            .name("Tools3000-InputHooks".to_string())
            .stack_size(128 * 1024)
            .spawn(move || unsafe {
                // 提升输入钩子线程优先级至 HIGHEST，避免 400 万像素高分屏 Slint 帧渲染抢占 CPU 触发 300ms LowLevelHooksTimeout
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
                // 强制初始化线程消息队列后再安装钩子并通告线程 ID，确保 spawn() 返回时 HOOK_*_INSTALLED 已反映真实挂钩状态
                let mut msg = MSG::default();
                let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                let tid = GetCurrentThreadId();

                let mut kbd_hook: Option<HHOOK> = None;
                let mut mouse_hook: Option<HHOOK> = None;
                let hinst = HINSTANCE(GetModuleHandleW(None).unwrap_or_default().0);

                let sync_hooks = |kbd: &mut Option<HHOOK>, mouse: &mut Option<HHOOK>| {
                    let want_k = HOOK_WANT_KBD.load(Ordering::Acquire);
                    let want_m = HOOK_WANT_MOUSE.load(Ordering::Acquire);
                    if want_k && kbd.is_none() {
                        match SetWindowsHookExW(
                            WH_KEYBOARD_LL,
                            Some(low_level_keyboard_proc),
                            Some(hinst),
                            0,
                        ) {
                            Ok(h) => {
                                *kbd = Some(h);
                            }
                            Err(e) => {
                                wk_warn!(
                                    "hook",
                                    "inputHook",
                                    "SetWindowsHookExW(WH_KEYBOARD_LL) failed: {:?} (gle={})",
                                    e,
                                    GetLastError().0
                                );
                            }
                        }
                    } else if !want_k {
                        if let Some(h) = kbd.take() {
                            let _ = UnhookWindowsHookEx(h);
                        }
                    }
                    HOOK_KBD_INSTALLED.store(kbd.is_some(), Ordering::Release);

                    if want_m && mouse.is_none() {
                        match SetWindowsHookExW(
                            WH_MOUSE_LL,
                            Some(low_level_mouse_proc),
                            Some(hinst),
                            0,
                        ) {
                            Ok(h) => {
                                *mouse = Some(h);
                            }
                            Err(e) => {
                                wk_warn!(
                                    "hook",
                                    "inputHook",
                                    "SetWindowsHookExW(WH_MOUSE_LL) failed: {:?} (gle={})",
                                    e,
                                    GetLastError().0
                                );
                            }
                        }
                    } else if !want_m {
                        if let Some(h) = mouse.take() {
                            let _ = UnhookWindowsHookEx(h);
                        }
                    }
                    HOOK_MOUSE_INSTALLED.store(mouse.is_some(), Ordering::Release);
                };

                sync_hooks(&mut kbd_hook, &mut mouse_hook);
                let _ = tx.send(tid);

                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    if msg.message == WM_HOOK_THREAD_RECONCILE {
                        sync_hooks(&mut kbd_hook, &mut mouse_hook);
                    } else if msg.message == WM_HOOK_THREAD_REINSTALL {
                        // 锁屏解锁 / 睡眠唤醒 / 时钟跳变健康自愈：安全卸载旧钩子、清空物理修饰键残留并重新挂钩
                        clear_hook_phys_mods();
                        if let Some(h) = kbd_hook.take() {
                            let _ = UnhookWindowsHookEx(h);
                        }
                        if let Some(h) = mouse_hook.take() {
                            let _ = UnhookWindowsHookEx(h);
                        }
                        HOOK_KBD_INSTALLED.store(false, Ordering::Release);
                        HOOK_MOUSE_INSTALLED.store(false, Ordering::Release);
                        sync_hooks(&mut kbd_hook, &mut mouse_hook);
                    } else {
                        let _ = TranslateMessage(&msg);
                        let _ = DispatchMessageW(&msg);
                    }
                }

                if let Some(h) = kbd_hook.take() {
                    let _ = UnhookWindowsHookEx(h);
                }
                if let Some(h) = mouse_hook.take() {
                    let _ = UnhookWindowsHookEx(h);
                }
                HOOK_KBD_INSTALLED.store(false, Ordering::Release);
                HOOK_MOUSE_INSTALLED.store(false, Ordering::Release);
            })
            .ok()?;

        match rx.recv_timeout(std::time::Duration::from_secs(3)) {
            Ok(tid) if tid != 0 => Some(Self {
                thread_id: tid,
                join_handle: Some(handle),
            }),
            _ => {
                let _ = handle.join();
                None
            }
        }
    }

    fn signal_reconcile(&self) {
        unsafe {
            let _ = PostThreadMessageW(
                self.thread_id,
                WM_HOOK_THREAD_RECONCILE,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }

    fn signal_reinstall(&self) {
        unsafe {
            let _ = PostThreadMessageW(
                self.thread_id,
                WM_HOOK_THREAD_REINSTALL,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }

    fn shutdown(&mut self) {
        HOOK_WANT_KBD.store(false, Ordering::Release);
        HOOK_WANT_MOUSE.store(false, Ordering::Release);
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(h) = self.join_handle.take() {
            let _ = h.join();
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 2. 主线程运行期状态与 WinEvent 调度（单线程 STA 零锁设计）
// ─────────────────────────────────────────────────────────────────────────────

struct ManagedRuntime {
    control_hwnd: HWND,
    config_path: PathBuf,
    config_dir: PathBuf,
    parent_handle: Option<HANDLE>,
    config: WindowKitConfig,
    muted_flags: usize,
    gfx: Option<SharedGraphics>,
    hook_worker: Option<InputHookWorker>,
    kbd_hook_active: bool,
    mouse_hook_active: bool,
    winevent_movesize: Option<HWINEVENTHOOK>,
    winevent_focus: Option<HWINEVENTHOOK>,
    winevent_location: Option<HWINEVENTHOOK>,
    winevent_destroy: Option<HWINEVENTHOOK>,
    winevent_minimize: Option<HWINEVENTHOOK>,
    winevent_hide: Option<HWINEVENTHOOK>,
    winevent_cloaked: Option<HWINEVENTHOOK>,
    winevent_show: Option<HWINEVENTHOOK>,
    quick_switch: QuickSwitchManager,
    snap_zones: SnapZonesManager,
    layout_hub: LayoutHubManager,
    layout_editor: LayoutEditorManager,
    workspace_capture: WorkspaceCaptureManager,
    workspace_hub: WorkspaceHubManager,
    workspace_progress: WorkspaceProgressOverlay,
    always_on_top: AlwaysOnTopManager,
    opacity: OpacityManager,
    alt_drag: AltDragManager,
    focus_border: FocusBorderManager,
    multi_monitor: MultiMonitorManager,
    last_hook_summary: String,
    anim_timer_active: bool,
    border_reconcile_timer_active: bool,
    wts_session_registered: bool,
    last_watch_instant: Instant,
    last_watch_wall: SystemTime,
    shutting_down: bool,
}

thread_local! {
    static RUNTIME: RefCell<Option<ManagedRuntime>> = const { RefCell::new(None) };
}

impl ManagedRuntime {
    fn new(
        control_hwnd: HWND,
        config_path: PathBuf,
        parent_handle: Option<HANDLE>,
        config: WindowKitConfig,
    ) -> Self {
        let config_dir = config_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let initial_muted = (if config.fullscreen_muted { MUTED_FLAG_FULLSCREEN } else { 0 })
            | (if config.remote_muted { MUTED_FLAG_REMOTE } else { 0 });
        HOOK_MUTED.store(initial_muted != 0, Ordering::Release);
        // 惰性按需创建 D2D/DWrite/WIC 共享工厂：无像素绘制需求时 0 图形初始化开销
        let gfx = None;
        Self {
            control_hwnd,
            config_path,
            config_dir,
            parent_handle,
            config,
            muted_flags: initial_muted,
            gfx,
            hook_worker: None,
            kbd_hook_active: false,
            mouse_hook_active: false,
            winevent_movesize: None,
            winevent_focus: None,
            winevent_location: None,
            winevent_destroy: None,
            winevent_minimize: None,
            winevent_hide: None,
            winevent_cloaked: None,
            winevent_show: None,
            quick_switch: QuickSwitchManager::new(control_hwnd),
            snap_zones: SnapZonesManager::new(),
            layout_hub: LayoutHubManager::new(control_hwnd),
            layout_editor: LayoutEditorManager::new(control_hwnd),
            workspace_capture: WorkspaceCaptureManager::new(control_hwnd),
            workspace_hub: WorkspaceHubManager::new(),
            workspace_progress: WorkspaceProgressOverlay::new(),
            always_on_top: AlwaysOnTopManager::new(),
            opacity: OpacityManager::new(),
            alt_drag: AltDragManager::new(),
            focus_border: FocusBorderManager::new(),
            multi_monitor: MultiMonitorManager::new(control_hwnd),
            last_hook_summary: String::new(),
            anim_timer_active: false,
            border_reconcile_timer_active: false,
            wts_session_registered: false,
            last_watch_instant: Instant::now(),
            last_watch_wall: SystemTime::now(),
            shutting_down: false,
        }
    }

    /// 按需惰性获取或重建 D2D/DWrite/WIC 共享工厂（冷路径可完整释放归还提交内存）
    fn ensure_gfx(&mut self) {
        if self.gfx.is_none() {
            self.gfx = SharedGraphics::new().ok();
        }
    }

    /// 按需同步 120ms 边框巡检定时器：仅在启用焦点边框或存在置顶窗口时运行，
    /// 两者皆无时立即 KillTimer 确保平时 0 唤醒、绝不反向重建已释放的 SharedGraphics！
    fn sync_border_reconcile_timer(&mut self) {
        if self.control_hwnd.0.is_null() {
            return;
        }
        let need_timer =
            self.config.features.focus_border || self.always_on_top.pinned_count() > 0;
        unsafe {
            if need_timer {
                if !self.border_reconcile_timer_active {
                    let _ = SetTimer(
                        Some(self.control_hwnd),
                        TIMER_BORDER_RECONCILE,
                        BORDER_RECONCILE_INTERVAL_MS,
                        None,
                    );
                    self.border_reconcile_timer_active = true;
                }
            } else {
                let _ = KillTimer(Some(self.control_hwnd), TIMER_BORDER_RECONCILE);
                self.border_reconcile_timer_active = false;
            }
        }
    }

    /// 锁屏解锁 / 睡眠唤醒 / 静音恢复 / 时钟跳变后的低级键盘与鼠标钩子健康自愈重挂
    fn reinstall_input_hooks(&mut self, reason: &str, trace_id: &str) {
        if self.shutting_down {
            return;
        }
        clear_hook_phys_mods();
        let want_k = HOOK_WANT_KBD.load(Ordering::Acquire);
        let want_m = HOOK_WANT_MOUSE.load(Ordering::Acquire);
        if !want_k && !want_m {
            return;
        }
        if let Some(worker) = self.hook_worker.as_ref() {
            worker.signal_reinstall();
        } else {
            self.hook_worker = InputHookWorker::spawn();
        }
        self.kbd_hook_active = want_k && self.hook_worker.is_some();
        self.mouse_hook_active = want_m && self.hook_worker.is_some();
        wk_info!(
            trace_id,
            "runtime",
            "self-healed low-level input hooks (reason={}, kbd={}, mouse={})",
            reason,
            self.kbd_hook_active,
            self.mouse_hook_active
        );
    }

    /// 统一按需驱动 60~120Hz 动效定时器：有活跃动画时开启，收敛瞬间立即 KillTimer 保持 0% CPU！
    fn ensure_animation_timer(&mut self) {
        let need = self.quick_switch.has_active_animation()
            || self.snap_zones.has_active_animation()
            || self.always_on_top.has_active_animation()
            || self.focus_border.has_active_animation();
        if need && !self.anim_timer_active && !self.control_hwnd.0.is_null() {
            unsafe {
                let _ = SetTimer(
                    Some(self.control_hwnd),
                    TIMER_ANIMATION_FRAME,
                    ANIMATION_FRAME_INTERVAL_MS,
                    None,
                );
            }
            self.anim_timer_active = true;
        } else if !need && self.anim_timer_active && !self.control_hwnd.0.is_null() {
            unsafe {
                let _ = KillTimer(Some(self.control_hwnd), TIMER_ANIMATION_FRAME);
            }
            self.anim_timer_active = false;
        }
    }

    fn is_muted(&self) -> bool {
        self.muted_flags != 0
    }

    fn schedule_cold_path_trim(&self) {
        if !self.control_hwnd.0.is_null() {
            unsafe {
                let _ = SetTimer(
                    Some(self.control_hwnd),
                    TIMER_COLD_PATH_TRIM,
                    COLD_PATH_TRIM_DELAY_MS,
                    None,
                );
                let _ = SetTimer(
                    Some(self.control_hwnd),
                    TIMER_SLINT_IDLE_PURGE,
                    SLINT_IDLE_PURGE_DELAY_MS,
                    None,
                );
            }
        }
    }

    /// 即将打开任意 Slint 窗口前立即取消冷态回收定时器，防止刚打开就被回收
    fn cancel_slint_idle_purge(&self) {
        if !self.control_hwnd.0.is_null() {
            unsafe {
                let _ = KillTimer(Some(self.control_hwnd), TIMER_SLINT_IDLE_PURGE);
            }
        }
    }

    /// 根据当前启用特性精确对账低级钩子、WinEventHook 与定时巡检器（未启用则 0 挂钩）
    fn reconcile_hooks(&mut self, trace_id: &str) {
        let f = self.config.features.clone();

        let qs_global = f.quick_switch && self.config.quick_switch.replace_alt_tab;
        let (same_app_vk, same_app_mods) =
            parse_same_app_hotkey(&self.config.quick_switch.same_app_hotkey).unwrap_or((0, 0));
        let qs_same_app =
            f.quick_switch && self.config.quick_switch.same_app_enabled && same_app_vk != 0;
        HOOK_QUICK_SWITCH_ENABLED.store(qs_global, Ordering::Release);
        HOOK_SAME_APP_SWITCH_ENABLED.store(qs_same_app, Ordering::Release);
        HOOK_SAME_APP_VK.store(same_app_vk as u32, Ordering::Release);
        HOOK_SAME_APP_MODS.store(same_app_mods, Ordering::Release);
        HOOK_ALT_DRAG_ENABLED.store(f.alt_drag, Ordering::Release);
        HOOK_ALT_DRAG_REQUIRE_CTRL.store(self.config.alt_drag.require_ctrl, Ordering::Release);
        HOOK_OPACITY_WHEEL_ENABLED.store(
            f.opacity && self.config.opacity.alt_wheel_enabled,
            Ordering::Release,
        );
        HOOK_SNAP_RCLICK_ENABLED.store(
            f.snap_zones && self.config.snap_zones.trigger_mode == SnapTriggerMode::RightClick,
            Ordering::Release,
        );
        let snap_wheel_switch = f.snap_zones && self.config.snap_zones.scroll_wheel_switch_layout;
        HOOK_SNAP_WHEEL_SWITCH_ENABLED.store(snap_wheel_switch, Ordering::Release);
        HOOK_SNAP_HAS_MULTIPLE_LAYOUTS.store(
            self.config.snap_zones.has_multiple_cyclable_layouts(),
            Ordering::Release,
        );

        let need_kbd = qs_global || qs_same_app;
        let need_mouse = f.alt_drag
            || (f.opacity && self.config.opacity.alt_wheel_enabled)
            || (f.snap_zones && self.config.snap_zones.trigger_mode == SnapTriggerMode::RightClick)
            || snap_wheel_switch;
        let need_movesize = f.snap_zones;
        let need_borders = f.always_on_top || f.focus_border;
        let need_focus_event = need_borders || f.quick_switch;
        let need_show_event = (f.snap_zones && self.config.snap_zones.remember_last_zone)
            || (f.multi_monitor && self.config.multi_monitor.center_new_windows);
        let need_destroy_event = need_borders || need_show_event || f.quick_switch;

        unsafe {
            // 1 & 2. 独立永不阻塞输入钩子线程按需装卸 WH_KEYBOARD_LL / WH_MOUSE_LL（零超时防摘钩）
            HOOK_WANT_KBD.store(need_kbd, Ordering::Release);
            HOOK_WANT_MOUSE.store(need_mouse, Ordering::Release);
            if need_kbd || need_mouse {
                if let Some(worker) = self.hook_worker.as_ref() {
                    worker.signal_reconcile();
                } else {
                    self.hook_worker = InputHookWorker::spawn();
                }
            } else if let Some(mut worker) = self.hook_worker.take() {
                worker.shutdown();
            }
            self.kbd_hook_active = need_kbd
                && self.hook_worker.is_some()
                && HOOK_KBD_INSTALLED.load(Ordering::Acquire);
            self.mouse_hook_active = need_mouse
                && self.hook_worker.is_some()
                && HOOK_MOUSE_INSTALLED.load(Ordering::Acquire);
            if !need_kbd {
                self.quick_switch.close_and_release(trace_id);
            }
            if !need_mouse {
                HOOK_ALT_DRAG_ACTIVE.store(0, Ordering::Release);
                self.alt_drag.end();
            }

            // 3. SnapZones 拖拽 MoveSize 事件钩子
            if need_movesize && self.winevent_movesize.is_none() {
                let h = SetWinEventHook(
                    EVENT_SYSTEM_MOVESIZESTART,
                    EVENT_SYSTEM_MOVESIZEEND,
                    None,
                    Some(win_event_proc),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                );
                if !h.is_invalid() {
                    self.winevent_movesize = Some(h);
                }
            } else if !need_movesize {
                if let Some(h) = self.winevent_movesize.take() {
                    let _ = UnhookWinEvent(h);
                }
                HOOK_SNAP_DRAGGING.store(false, Ordering::Release);
                let _ = KillTimer(Some(self.control_hwnd), TIMER_SNAP_DRAG_POLL);
                self.snap_zones.cancel_and_cleanup();
            }

            // 4. 前景切换追踪（供置顶/焦点边框与 QuickSwitch 事件驱动真 MRU 历史栈共享，0 轮询）
            if need_focus_event && self.winevent_focus.is_none() {
                let h = SetWinEventHook(
                    EVENT_SYSTEM_FOREGROUND,
                    EVENT_SYSTEM_FOREGROUND,
                    None,
                    Some(win_event_proc),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                );
                if !h.is_invalid() {
                    self.winevent_focus = Some(h);
                    if f.quick_switch {
                        self.quick_switch.seed_initial_mru();
                    }
                }
            } else if !need_focus_event {
                if let Some(h) = self.winevent_focus.take() {
                    let _ = UnhookWinEvent(h);
                }
            }

            // 4b. 置顶边框与焦点边框 WinEvent 跟踪钩子
            if need_borders {
                if self.winevent_location.is_none() {
                    let h = SetWinEventHook(
                        EVENT_OBJECT_LOCATIONCHANGE,
                        EVENT_OBJECT_LOCATIONCHANGE,
                        None,
                        Some(win_event_proc),
                        0,
                        0,
                        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                    );
                    if !h.is_invalid() {
                        self.winevent_location = Some(h);
                    }
                }
                if self.winevent_minimize.is_none() {
                    let h = SetWinEventHook(
                        EVENT_SYSTEM_MINIMIZESTART,
                        EVENT_SYSTEM_MINIMIZEEND,
                        None,
                        Some(win_event_proc),
                        0,
                        0,
                        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                    );
                    if !h.is_invalid() {
                        self.winevent_minimize = Some(h);
                    }
                }
                // 捕获微信/托盘常驻/UWP 窗口隐藏与虚拟桌面 Cloak，实现 0ms 瞬隐杜绝鬼影边框
                if self.winevent_hide.is_none() {
                    let h = SetWinEventHook(
                        EVENT_OBJECT_HIDE,
                        EVENT_OBJECT_HIDE,
                        None,
                        Some(win_event_proc),
                        0,
                        0,
                        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                    );
                    if !h.is_invalid() {
                        self.winevent_hide = Some(h);
                    }
                }
                if self.winevent_cloaked.is_none() {
                    let h = SetWinEventHook(
                        EVENT_OBJECT_CLOAKED,
                        EVENT_OBJECT_CLOAKED,
                        None,
                        Some(win_event_proc),
                        0,
                        0,
                        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                    );
                    if !h.is_invalid() {
                        self.winevent_cloaked = Some(h);
                    }
                }
                if self.winevent_movesize.is_none() {
                    let h = SetWinEventHook(
                        EVENT_SYSTEM_MOVESIZESTART,
                        EVENT_SYSTEM_MOVESIZEEND,
                        None,
                        Some(win_event_proc),
                        0,
                        0,
                        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                    );
                    if !h.is_invalid() {
                        self.winevent_movesize = Some(h);
                    }
                }
            } else {
                for slot in [
                    &mut self.winevent_location,
                    &mut self.winevent_minimize,
                    &mut self.winevent_hide,
                    &mut self.winevent_cloaked,
                ] {
                    if let Some(h) = slot.take() {
                        let _ = UnhookWinEvent(h);
                    }
                }
            }

            // 5. 新窗口自动吸附 (rememberLastZone) / 新窗口自动居中 (centerNewWindows) 按需挂接 EVENT_OBJECT_SHOW
            if need_show_event && self.winevent_show.is_none() {
                let h = SetWinEventHook(
                    EVENT_OBJECT_SHOW,
                    EVENT_OBJECT_SHOW,
                    None,
                    Some(win_event_proc),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                );
                if !h.is_invalid() {
                    self.winevent_show = Some(h);
                }
            } else if !need_show_event {
                if let Some(h) = self.winevent_show.take() {
                    let _ = UnhookWinEvent(h);
                }
            }
            // 按需维护窗口销毁钩子（供边框 / 自动居中 / 自动吸附 / QuickSwitch MRU 及时清理已关句柄）
            if need_destroy_event && self.winevent_destroy.is_none() {
                let h = SetWinEventHook(
                    EVENT_OBJECT_DESTROY,
                    EVENT_OBJECT_DESTROY,
                    None,
                    Some(win_event_proc),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                );
                if !h.is_invalid() {
                    self.winevent_destroy = Some(h);
                }
            } else if !need_destroy_event {
                if let Some(h) = self.winevent_destroy.take() {
                    let _ = UnhookWinEvent(h);
                }
            }
        }

        let muted = self.is_muted();
        let overlay_active = self.quick_switch.is_open()
            || self.layout_editor.is_open()
            || self.layout_hub.is_visible();
        let mut did_redraw = false;

        if !f.focus_border {
            self.focus_border.destroy();
        } else {
            did_redraw |= self.focus_border.refresh(
                &self.config,
                &mut self.gfx,
                muted,
                overlay_active,
            );
        }

        if !f.always_on_top {
            self.always_on_top.cleanup_overlays();
        } else if self.always_on_top.pinned_count() > 0 {
            did_redraw |= self
                .always_on_top
                .sync_borders(&self.config, &mut self.gfx, muted);
        }
        if did_redraw {
            self.schedule_cold_path_trim();
        }

        if !f.multi_monitor {
            self.multi_monitor.restore_all_tray(trace_id);
        }

        let summary = format!(
            "active={:?} kbd={} mouse={} movesize={} borders={} show={}",
            f.active_names(),
            self.kbd_hook_active,
            self.mouse_hook_active,
            self.winevent_movesize.is_some(),
            need_borders,
            self.winevent_show.is_some()
        );
        if summary != self.last_hook_summary {
            self.last_hook_summary = summary.clone();
            wk_info!(trace_id, "runtime", "hooks reconciled: {}", summary);
        } else {
            wk_debug!(trace_id, "runtime", "hooks unchanged: {}", summary);
        }
        self.sync_border_reconcile_timer();
        self.ensure_animation_timer();
    }

    fn reload_config(&mut self, trace_id: &str) {
        match WindowKitConfig::load_from_file(&self.config_path) {
            Ok(new_cfg) => {
                let log_dir = resolve_log_dir(&new_cfg, &self.config_path);
                configure_logger(
                    Some(&log_dir),
                    LogLevel::from_str_config(&new_cfg.log_level),
                );
                self.config = new_cfg;
                let synced_muted =
                    (if self.config.fullscreen_muted { MUTED_FLAG_FULLSCREEN } else { 0 })
                        | (if self.config.remote_muted { MUTED_FLAG_REMOTE } else { 0 });
                if synced_muted != self.muted_flags {
                    self.set_muted_flags(synced_muted, trace_id);
                }
                if !self.config.should_stay_resident() {
                    wk_info!(
                        trace_id,
                        "runtime",
                        "config disabled or 0 features active, initiating graceful shutdown"
                    );
                    self.graceful_shutdown(trace_id);
                    return;
                }
                self.reconcile_hooks(trace_id);
                self.quick_switch.refresh_theme_if_open(&self.config);
                self.layout_hub
                    .refresh_theme_if_open(&self.config, self.gfx.as_ref());
                self.workspace_hub.refresh_theme_if_open(&self.config);
            }
            Err(err) => {
                wk_warn!(trace_id, "runtime", "reload config failed: {}", err);
            }
        }
    }

    fn set_muted_flags(&mut self, flags: usize, trace_id: &str) {
        let was_muted = self.is_muted();
        self.muted_flags = flags;
        let muted = self.is_muted();
        HOOK_MUTED.store(muted, Ordering::Release);
        if muted {
            // 仅在刚切入静音态且不处于原生 Alt+Tab 黏滞会话时清空物理修饰键，
            // 避免全屏与远控掩码切换期间误抹正在进行中的原生 Alt+Tab 黏滞锁定。
            if !was_muted && !HOOK_NATIVE_ALT_TAB_SESSION.load(Ordering::Acquire) {
                clear_hook_phys_mods();
            }
            HOOK_ALT_DRAG_ACTIVE.store(0, Ordering::Release);
            self.alt_drag.end();
            self.focus_border.hide();
            self.snap_zones.cancel_and_cleanup();
            HOOK_SNAP_DRAGGING.store(false, Ordering::Release);
            if self.quick_switch.is_open() {
                self.quick_switch.close_and_release(trace_id);
            }
            if self.workspace_hub.is_open() {
                self.workspace_hub.close_and_release(false, trace_id);
            }
        } else {
            // 解除静音仅切回无锁原子 HOOK_MUTED=false，绝不再强行摘钩重建或清空正在按住的 Alt 状态，
            // 彻底消除切出远控/全屏瞬间连按 Alt+Tab 漏出 Windows 原生切屏的空窗期；
            // 仅当检测到目标钩子实际未挂载时才触发增量补挂。
            if was_muted {
                let missing_kbd = HOOK_WANT_KBD.load(Ordering::Acquire)
                    && !HOOK_KBD_INSTALLED.load(Ordering::Acquire);
                let missing_mouse = HOOK_WANT_MOUSE.load(Ordering::Acquire)
                    && !HOOK_MOUSE_INSTALLED.load(Ordering::Acquire);
                if missing_kbd || missing_mouse {
                    if let Some(worker) = self.hook_worker.as_ref() {
                        worker.signal_reconcile();
                    }
                }
            }
            if self.config.features.focus_border || self.always_on_top.pinned_count() > 0 {
                let qs_open = self.quick_switch.is_open();
                let mut did_redraw = self.focus_border.refresh(
                    &self.config,
                    &mut self.gfx,
                    false,
                    qs_open,
                );
                did_redraw |= self
                    .always_on_top
                    .sync_borders(&self.config, &mut self.gfx, false);
                if did_redraw {
                    self.schedule_cold_path_trim();
                }
            }
            self.sync_border_reconcile_timer();
        }
        let fs_muted = (flags & MUTED_FLAG_FULLSCREEN) != 0;
        let rd_muted = (flags & MUTED_FLAG_REMOTE) != 0;
        wk_debug!(
            trace_id,
            "runtime",
            "muted flags updated: 0x{:x} (fullscreen={} remote={})",
            flags,
            fs_muted,
            rd_muted
        );
    }

    fn execute_action(&mut self, action_id: usize, arg: isize, trace_id: &str) {
        // 可选显式目标 HWND（来自 lParam 或 window_kit_action.json 的 targetHwnd 字段），
        // 动作结束自动通过 RAII Guard 归零，日常快捷键路径无负载直通 GetForegroundWindow。
        let mut explicit_target: Option<HWND> = None;
        if matches!(
            action_id,
            ACTION_TOGGLE_ALWAYS_ON_TOP
                | ACTION_OPACITY_UP
                | ACTION_OPACITY_DOWN
                | ACTION_OPACITY_RESET
                | ACTION_RESTORE_FROM_ZONE
                | ACTION_MOVE_NEXT_MONITOR
                | ACTION_MINIMIZE_TO_TRAY
        ) && arg > 0x100
        {
            explicit_target = Some(HWND(arg as *mut c_void));
        } else if matches!(
            action_id,
            ACTION_TOGGLE_ALWAYS_ON_TOP
                | ACTION_OPACITY_UP
                | ACTION_OPACITY_DOWN
                | ACTION_OPACITY_RESET
                | ACTION_MOVE_NEXT_ZONE
                | ACTION_MOVE_PREV_ZONE
                | ACTION_MOVE_ZONE_INDEX
                | ACTION_RESTORE_FROM_ZONE
                | ACTION_MOVE_NEXT_MONITOR
                | ACTION_MINIMIZE_TO_TRAY
        ) {
            let payload_path = self.config_dir.join(FILE_ACTION_PAYLOAD);
            if let Ok(raw) = std::fs::read_to_string(&payload_path) {
                if let Ok(val) = parse_json(&raw) {
                    if let Some(hwnd_num) = val.get("targetHwnd").and_then(|v| v.as_f64()) {
                        let raw_hwnd = hwnd_num as isize;
                        if raw_hwnd > 0x100 {
                            explicit_target = Some(HWND(raw_hwnd as *mut c_void));
                        }
                    }
                }
            }
        }
        let _target_guard = ActionTargetOverrideGuard::enter(explicit_target);

        wk_debug!(
            trace_id,
            "action",
            "dispatch action={} arg={} schemaVersion={}",
            action_id,
            arg,
            self.config.schema_version
        );

        // 兼容宿主 WindowKitController (schemaVersion == 1) 的 1..16 动作码表
        if self.config.schema_version == 1 {
            match action_id {
                7 => {
                    let _ = self
                        .multi_monitor
                        .move_foreground_to_monitor(1, &self.config, trace_id);
                    return;
                }
                8 => {
                    let _ = self
                        .multi_monitor
                        .move_foreground_to_monitor(-1, &self.config, trace_id);
                    return;
                }
                10 => {
                    if arg > 0 {
                        if self.config.multi_monitor.enable_tray_minimize {
                            let target = HWND(arg as usize as *mut std::ffi::c_void);
                            let _ = self.multi_monitor.minimize_hwnd_to_tray(
                                target,
                                &self.config,
                                trace_id,
                            );
                        }
                    } else {
                        let _ = self
                            .multi_monitor
                            .minimize_foreground_to_tray(&self.config, trace_id);
                    }
                    return;
                }
                11 => {
                    let _ = self.multi_monitor.restore_all_tray(trace_id);
                    return;
                }
                12 => {
                    if !self.quick_switch.is_open() {
                        self.cancel_slint_idle_purge();
                    }
                    let tray_list = self.multi_monitor.list_tray_windows();
                    let closed = self.quick_switch.toggle_programmatic(
                        &tray_list,
                        &self.config,
                        self.gfx.as_ref(),
                        trace_id,
                    );
                    if closed {
                        self.schedule_cold_path_trim();
                    }
                    return;
                }
                13 => {
                    if arg >= 0 {
                        if let Some(profile) =
                            self.config.workspaces.items.get(arg as usize).cloned()
                        {
                            launch_workspace_async(
                                profile,
                                self.config.clone(),
                                self.control_hwnd,
                                trace_id.to_string(),
                            );
                        }
                    }
                    return;
                }
                14 => {
                    let duration = if arg > 0 { arg } else { 2000 };
                    self.dispatch_zones_preview(duration, trace_id);
                    return;
                }
                15 => {
                    if arg >= 0 {
                        self.snap_zones.move_foreground_to_zone_index(
                            arg as usize,
                            &self.config,
                            trace_id,
                        );
                    }
                    return;
                }
                16 => {
                    if !self.quick_switch.is_open()
                        && !self.snap_zones.is_dragging()
                        && !self.alt_drag.is_active()
                    {
                        trim_working_set_cold_path();
                    }
                    return;
                }
                _ => {}
            }
        }

        match action_id {
            ACTION_TOGGLE_ALWAYS_ON_TOP => {
                let (target_hwnd, outcome) = if let Some(target) = explicit_target {
                    (
                        target,
                        self.always_on_top
                            .toggle_window(target, &self.config, &mut self.gfx, trace_id),
                    )
                } else {
                    self.always_on_top
                        .toggle_foreground(&self.config, &mut self.gfx, trace_id)
                };
                if outcome != AlwaysOnTopToggleOutcome::Ignored {
                    notify_host_always_on_top_result(target_hwnd, outcome, trace_id);
                }
                self.sync_border_reconcile_timer();
                self.ensure_animation_timer();
                self.schedule_cold_path_trim();
            }
            ACTION_OPACITY_UP => {
                self.opacity.adjust_foreground(1, &self.config, trace_id);
            }
            ACTION_OPACITY_DOWN => {
                self.opacity.adjust_foreground(-1, &self.config, trace_id);
            }
            ACTION_OPACITY_RESET => {
                self.opacity.reset_foreground(&self.config, trace_id);
            }
            ACTION_MOVE_NEXT_ZONE => {
                self.snap_zones
                    .move_foreground_relative(1, &self.config, trace_id);
            }
            ACTION_MOVE_PREV_ZONE => {
                self.snap_zones
                    .move_foreground_relative(-1, &self.config, trace_id);
            }
            ACTION_MOVE_ZONE_INDEX => {
                if arg >= 0 {
                    self.snap_zones.move_foreground_to_zone_index(
                        arg as usize,
                        &self.config,
                        trace_id,
                    );
                }
            }
            ACTION_RESTORE_FROM_ZONE => {
                self.snap_zones
                    .restore_foreground_from_zone(&self.config, trace_id);
            }
            ACTION_RESCUE_OFFSCREEN_WINDOWS => {
                let _ = self
                    .multi_monitor
                    .rescue_offscreen_windows(&self.config, trace_id);
            }
            ACTION_MOVE_NEXT_MONITOR => {
                let _ = self
                    .multi_monitor
                    .move_foreground_to_monitor(1, &self.config, trace_id);
            }
            ACTION_MINIMIZE_TO_TRAY => {
                if arg > 0 {
                    if self.config.multi_monitor.enable_tray_minimize {
                        let target = HWND(arg as usize as *mut std::ffi::c_void);
                        let _ = self.multi_monitor.minimize_hwnd_to_tray(
                            target,
                            &self.config,
                            trace_id,
                        );
                    }
                } else {
                    let _ = self
                        .multi_monitor
                        .minimize_foreground_to_tray(&self.config, trace_id);
                }
            }
            ACTION_RESTORE_ALL_TRAY => {
                let _ = self.multi_monitor.restore_all_tray(trace_id);
            }
            ACTION_OPEN_QUICK_SWITCH => {
                if !self.quick_switch.is_open() {
                    self.cancel_slint_idle_purge();
                    self.ensure_gfx();
                }
                let tray_list = self.multi_monitor.list_tray_windows();
                let closed = self.quick_switch.toggle_programmatic(
                    &tray_list,
                    &self.config,
                    self.gfx.as_ref(),
                    trace_id,
                );
                if closed {
                    self.schedule_cold_path_trim();
                }
                self.ensure_animation_timer();
            }
            ACTION_CAPTURE_WORKSPACE => {
                // 两阶段零阻塞捕获：主线程瞬时快照几何，重型 COM/磁盘/图标编码下沉独立 STA 后台线程
                let snapshot = capture_desktop_snapshot(&self.config, None);
                let out_path = self.config_dir.join(FILE_CAPTURE_WORKSPACE);
                let trace_owned = trace_id.to_string();
                let _ = std::thread::Builder::new()
                    .name("wk-action-capture".to_string())
                    .spawn(move || {
                        let com_inited =
                            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };
                        let (json, timing) = materialize_workspace_snapshot_json(snapshot);
                        if let Err(e) = write_text_file_atomic(&out_path, &json.to_string_pretty())
                        {
                            wk_error!(
                                &trace_owned,
                                "workspaces",
                                "capture write failed: {}",
                                e
                            );
                        } else {
                            wk_info!(
                                &trace_owned,
                                "workspaces",
                                "captured workspace v2 (apps={}, enum={}ms, ctx={}ms, resolve={}ms, icon={}ms, total={}ms) -> {}",
                                timing.app_count,
                                timing.enum_ms,
                                timing.ctx_ms,
                                timing.resolve_ms,
                                timing.icon_ms,
                                timing.total_ms,
                                out_path.display()
                            );
                        }
                        if com_inited {
                            unsafe {
                                CoUninitialize();
                            }
                        }
                    });
            }
            ACTION_LAUNCH_WORKSPACE => {
                let payload_path = self.config_dir.join(FILE_ACTION_PAYLOAD);
                if let Ok(raw) = std::fs::read_to_string(&payload_path) {
                    if let Ok(val) = parse_json(&raw) {
                        let ws_id = val.get_str("workspaceId", "").trim().to_string();
                        if let Some(profile) = self
                            .config
                            .workspaces
                            .items
                            .iter()
                            .find(|w| w.id == ws_id)
                            .cloned()
                        {
                            launch_workspace_async(
                                profile,
                                self.config.clone(),
                                self.control_hwnd,
                                trace_id.to_string(),
                            );
                        } else {
                            wk_warn!(
                                trace_id,
                                "workspaces",
                                "workspaceId '{}' not found in config",
                                ws_id
                            );
                        }
                    }
                }
            }
            ACTION_IMPORT_POWERTOYS_ZONES => {
                let out_path = self.config_dir.join(FILE_IMPORT_POWERTOYS);
                if let Err(e) = run_import_powertoys(&out_path, None) {
                    wk_warn!(trace_id, "snapZones", "PowerToys import failed: {}", e);
                } else {
                    wk_info!(
                        trace_id,
                        "snapZones",
                        "imported PowerToys zones to {}",
                        out_path.display()
                    );
                }
            }
            ACTION_QUERY_MONITORS => {
                let monitors = enumerate_monitors();
                let json = monitors_to_json(&monitors);
                let out_path = self.config_dir.join(FILE_QUERY_MONITORS);
                if let Err(e) = write_text_file_atomic(&out_path, &json.to_string_pretty()) {
                    wk_error!(trace_id, "monitors", "query monitors write failed: {}", e);
                }
            }
            ACTION_QUERY_RUNTIME_STATS => {
                let active = self.config.features.active_names();
                let json = query_runtime_stats_json(
                    self.always_on_top.pinned_count(),
                    self.multi_monitor.tray_minimized_count(),
                    &active,
                );
                let out_path = self.config_dir.join(FILE_RUNTIME_STATS);
                if let Err(e) = write_text_file_atomic(&out_path, &json.to_string_pretty()) {
                    wk_error!(trace_id, "stats", "runtime stats write failed: {}", e);
                }
            }
            ACTION_SHOW_ZONES_PREVIEW => {
                self.dispatch_zones_preview(arg, trace_id);
            }
            ACTION_OPEN_LAYOUT_EDITOR => {
                // 打开双层共视布局管理器（或按 directEditor / layoutId 直入 1:1 全屏编辑区域）
                self.snap_zones.hide_preview_overlay();
                self.focus_border.hide();
                let mut monitor_id: Option<String> = None;
                let mut desktop_id: Option<String> = None;
                let mut layout_id: Option<String> = None;
                let mut direct_editor = false;
                let mut restore_settings_hwnd = if arg > 0x100 { Some(arg) } else { None };
                let mut ui_lang = self.config.ui_lang.clone();

                let payload_path = self.config_dir.join(FILE_ACTION_PAYLOAD);
                if let Ok(raw) = std::fs::read_to_string(&payload_path) {
                    if let Ok(val) = parse_json(&raw) {
                        let mid = val.get_str("monitorId", "").trim().to_string();
                        if !mid.is_empty() {
                            monitor_id = Some(mid);
                        }
                        let did = val.get_str("desktopId", "").trim().to_string();
                        if !did.is_empty() {
                            desktop_id = Some(did);
                        }
                        let lid = val.get_str("layoutId", "").trim().to_string();
                        if !lid.is_empty() {
                            layout_id = Some(lid);
                        }
                        direct_editor = val.get_bool("directEditor", false);
                        if let Some(rh) = val.get("restoreSettingsHwnd").and_then(|v| v.as_f64()) {
                            let raw_h = rh as isize;
                            if raw_h > 0x100 {
                                restore_settings_hwnd = Some(raw_h);
                            }
                        }
                        let lang = val.get_str("uiLang", "").trim().to_string();
                        if !lang.is_empty() {
                            ui_lang = lang;
                        }
                    }
                }
                self.ensure_gfx();
                if direct_editor || layout_id.is_some() {
                    let req = OpenEditorRequest {
                        monitor_id,
                        desktop_id,
                        layout_id,
                        restore_settings_hwnd,
                        ui_lang,
                        return_to_hub: false,
                        initial_mode: None,
                        custom_name: None,
                        is_new_custom: false,
                    };
                    let _ = self
                        .layout_editor
                        .open(req, &self.config, self.gfx.as_ref(), trace_id);
                } else {
                    self.cancel_slint_idle_purge();
                    let req = OpenHubRequest {
                        monitor_id,
                        desktop_id,
                        restore_settings_hwnd,
                        ui_lang,
                    };
                    let _ = self
                        .layout_hub
                        .open(req, &self.config, self.gfx.as_ref(), trace_id);
                }
            }
            ACTION_APPLY_LAYOUT_HOTKEY_DIGIT => {
                if (0..=9).contains(&arg) {
                    if self
                        .snap_zones
                        .apply_layout_by_hotkey_digit(arg as u8, &mut self.config, trace_id)
                        .is_some()
                    {
                        notify_host_hub_sync(&self.config, &self.config_dir, true, false, trace_id);
                        self.dispatch_zones_preview(1200, trace_id);
                    }
                }
            }
            ACTION_START_WORKSPACE_CAPTURE => {
                self.snap_zones.hide_preview_overlay();
                self.focus_border.hide();
                let mut req = StartCaptureRequest {
                    workspace_id: None,
                    restore_settings_hwnd: if arg > 0x100 { Some(arg) } else { None },
                    ui_lang: self.config.ui_lang.clone(),
                };
                let payload_path = self.config_dir.join(FILE_ACTION_PAYLOAD);
                if let Ok(raw) = std::fs::read_to_string(&payload_path) {
                    if let Ok(val) = parse_json(&raw) {
                        let wid = val.get_str("workspaceId", "").trim().to_string();
                        if !wid.is_empty() {
                            req.workspace_id = Some(wid);
                        }
                        if let Some(rh) = val.get("restoreSettingsHwnd").and_then(|v| v.as_f64()) {
                            let raw_h = rh as isize;
                            if raw_h > 0x100 {
                                req.restore_settings_hwnd = Some(raw_h);
                            }
                        }
                        let lang = val.get_str("uiLang", "").trim().to_string();
                        if !lang.is_empty() {
                            req.ui_lang = lang;
                        }
                    }
                }
                self.cancel_slint_idle_purge();
                self.ensure_gfx();
                let _ = self
                    .workspace_capture
                    .start(req, &self.config, self.gfx.as_ref(), trace_id);
            }
            ACTION_PREVIEW_BORDER_STYLE => {
                // arg == 1 预览置顶边框；其余预览焦点边框；可通过 action payload 传入实时未保存颜色/粗细
                let mut color_hex = if arg == 1 {
                    self.config.always_on_top.border_color.clone()
                } else {
                    self.config.focus_border.border_color.clone()
                };
                let mut width_px = if arg == 1 {
                    self.config.always_on_top.border_width
                } else {
                    self.config.focus_border.border_width
                };
                let mut radius = self.config.focus_border.corner_radius;
                let mut opacity = if arg == 1 {
                    0.95
                } else {
                    self.config.focus_border.opacity
                };
                let payload_path = self.config_dir.join(FILE_ACTION_PAYLOAD);
                if let Ok(raw) = std::fs::read_to_string(&payload_path) {
                    if let Ok(val) = parse_json(&raw) {
                        let c = val.get_str("borderColor", "").trim().to_string();
                        if !c.is_empty() {
                            color_hex = c;
                        }
                        let w_val = val.get_i32("borderWidth", -1);
                        if w_val > 0 {
                            width_px = w_val;
                        }
                        let r_val = val.get_i32("cornerRadius", -1);
                        if r_val >= 0 {
                            radius = r_val;
                        }
                        if let Some(op) = val.get("opacity").and_then(|v| v.as_f64()) {
                            opacity = op as f32;
                        }
                    }
                }
                self.ensure_gfx();
                if self.focus_border.preview_style_on_foreground(
                    &color_hex,
                    width_px,
                    radius,
                    opacity,
                    &self.config,
                    self.gfx.as_ref(),
                ) {
                    unsafe {
                        let _ = SetTimer(
                            Some(self.control_hwnd),
                            TIMER_BORDER_PREVIEW_HIDE,
                            BORDER_STYLE_PREVIEW_MS,
                            None,
                        );
                    }
                }
            }
            ACTION_OPEN_LAYOUT_EDITOR_DIRECT => {
                self.snap_zones.hide_preview_overlay();
                self.focus_border.hide();
                let req = OpenEditorRequest {
                    monitor_id: None,
                    desktop_id: None,
                    layout_id: None,
                    restore_settings_hwnd: if arg > 0x100 { Some(arg) } else { None },
                    ui_lang: self.config.ui_lang.clone(),
                    return_to_hub: false,
                    initial_mode: None,
                    custom_name: None,
                    is_new_custom: false,
                };
                self.ensure_gfx();
                let _ = self
                    .layout_editor
                    .open(req, &self.config, self.gfx.as_ref(), trace_id);
            }
            ACTION_APPLY_LAYOUT_BY_ID => {
                let payload_path = self.config_dir.join(FILE_ACTION_PAYLOAD);
                let mut layout_id = String::new();
                if let Ok(raw) = std::fs::read_to_string(&payload_path) {
                    if let Ok(val) = parse_json(&raw) {
                        layout_id = val.get_str("layoutId", "").trim().to_string();
                    }
                }
                if !layout_id.is_empty()
                    && self
                        .snap_zones
                        .apply_layout_by_id(&layout_id, &mut self.config, trace_id)
                        .is_some()
                {
                    notify_host_hub_sync(&self.config, &self.config_dir, true, false, trace_id);
                    self.dispatch_zones_preview(1200, trace_id);
                } else {
                    // 未指定或目标布局已被删除时回退打开布局管理器，避免手势静默无反馈
                    self.cancel_slint_idle_purge();
                    let req = OpenHubRequest {
                        monitor_id: None,
                        desktop_id: None,
                        restore_settings_hwnd: None,
                        ui_lang: self.config.ui_lang.clone(),
                    };
                    self.ensure_gfx();
                    let _ = self
                        .layout_hub
                        .open(req, &self.config, self.gfx.as_ref(), trace_id);
                }
            }
            ACTION_OPEN_WORKSPACE_HUB => {
                if !self.workspace_hub.is_open() {
                    self.cancel_slint_idle_purge();
                    self.focus_border.hide();
                }
                let mut req = OpenWorkspaceHubRequest {
                    prev_hwnd: if arg > 0x100 { arg } else { 0 },
                    is_file_dialog: false,
                    target_process_name: String::new(),
                    ui_lang: self.config.ui_lang.clone(),
                };
                let payload_path = self.config_dir.join(FILE_ACTION_PAYLOAD);
                if let Ok(raw) = std::fs::read_to_string(&payload_path) {
                    if let Ok(val) = parse_json(&raw) {
                        if let Some(ph) = val.get("prevHwnd").and_then(|v| v.as_f64()) {
                            let raw_h = ph as isize;
                            if raw_h > 0x100 {
                                req.prev_hwnd = raw_h;
                            }
                        }
                        req.is_file_dialog = val.get_bool("isFileDialog", false);
                        let proc_name = val.get_str("targetProcessName", "").trim().to_string();
                        if !proc_name.is_empty() {
                            req.target_process_name = proc_name;
                        }
                        let lang = val.get_str("uiLang", "").trim().to_string();
                        if !lang.is_empty() {
                            req.ui_lang = lang;
                        }
                    }
                }
                let closed = self.workspace_hub.toggle_or_open(req, &self.config, trace_id);
                if closed {
                    self.schedule_cold_path_trim();
                }
            }
            ACTION_LAUNCH_WORKSPACE_ITEM => {
                let payload_path = self.config_dir.join(FILE_ACTION_PAYLOAD);
                if let Ok(raw) = std::fs::read_to_string(&payload_path) {
                    if let Ok(val) = parse_json(&raw) {
                        let ws_id = val.get_str("workspaceId", "").trim().to_string();
                        let app_idx = val
                            .get("appIndex")
                            .or_else(|| val.get("index"))
                            .and_then(|v| v.as_usize());
                        let mode = SingleLaunchMode::from_str_value(val.get_str("mode", "default"));
                        // 优先采用随消息直传的编辑态草稿条目（改路径或刚手动添加未保存即可即时点开测试）
                        let direct_entry = val.get("app").map(|direct_app| {
                            crate::core::config::WorkspaceAppEntry {
                                entry_kind: direct_app.get_str("entryKind", "").trim().to_string(),
                                project_path: direct_app
                                    .get_str("projectPath", "")
                                    .trim()
                                    .to_string(),
                                exe_path: direct_app.get_str("exePath", "").to_string(),
                                args: direct_app.get_str("args", "").to_string(),
                                process_name: direct_app.get_str("processName", "").to_string(),
                                app_name: direct_app.get_str("appName", "").to_string(),
                                title_hint: direct_app.get_str("titleHint", "").to_string(),
                                aumid: direct_app.get_str("aumid", "").to_string(),
                                monitor_id: String::new(),
                                monitor_friendly: String::new(),
                                monitor_orientation: None,
                                monitor_index: None,
                                zone_index: None,
                                zone_indices: Vec::new(),
                                rel_rect: None,
                                rect: None,
                                maximized: direct_app.get_bool("maximized", false),
                                minimized: direct_app.get_bool("minimized", false),
                                run_as_admin: direct_app.get_bool("runAsAdmin", false),
                                always_on_top: false,
                                opacity_percent: None,
                            }
                        });
                        let target_entry = direct_entry.or_else(|| {
                            let idx = app_idx?;
                            self.config
                                .workspaces
                                .items
                                .iter()
                                .find(|w| w.id == ws_id)
                                .and_then(|profile| profile.apps.get(idx).cloned())
                        });
                        if let Some(entry) = target_entry {
                            launch_single_workspace_item_async(
                                entry,
                                self.config.clone(),
                                self.control_hwnd,
                                mode,
                                trace_id.to_string(),
                            );
                        }
                    }
                }
            }
            _ => {
                wk_warn!(trace_id, "action", "unknown action id={}", action_id);
            }
        }
    }

    fn dispatch_zones_preview(&mut self, duration_ms: isize, trace_id: &str) {
        unsafe {
            let _ = KillTimer(Some(self.control_hwnd), TIMER_ZONES_PREVIEW_HIDE);
        }
        if duration_ms <= 0 {
            self.snap_zones.hide_preview_overlay();
            self.schedule_cold_path_trim();
        } else {
            let duration = (duration_ms as u32).clamp(150, 30_000);
            self.ensure_gfx();
            if self.snap_zones.show_preview_overlay(
                &self.config,
                self.gfx.as_ref(),
                true,
                trace_id,
            ) {
                unsafe {
                    let _ = SetTimer(
                        Some(self.control_hwnd),
                        TIMER_ZONES_PREVIEW_HIDE,
                        duration,
                        None,
                    );
                }
                self.ensure_animation_timer();
            }
        }
    }

    fn handle_win_event(&mut self, event: u32, hwnd: HWND) {
        if self.shutting_down {
            return;
        }
        match event {
            EVENT_SYSTEM_MOVESIZESTART => {
                if self.always_on_top.pinned_count() > 0 {
                    self.always_on_top.on_move_size_start(hwnd);
                }
                if self.config.features.focus_border {
                    self.focus_border.on_move_size_start(hwnd);
                }
                self.ensure_animation_timer();
                if self
                    .snap_zones
                    .on_move_size_start(hwnd, &self.config, self.is_muted())
                {
                    HOOK_SNAP_DRAGGING.store(true, Ordering::Release);
                    unsafe {
                        let _ = SetTimer(
                            Some(self.control_hwnd),
                            TIMER_SNAP_DRAG_POLL,
                            SNAP_DRAG_POLL_INTERVAL_MS,
                            None,
                        );
                    }
                }
            }
            EVENT_SYSTEM_MOVESIZEEND => {
                self.always_on_top.on_move_size_end(hwnd);
                self.focus_border.on_move_size_end();
                HOOK_SNAP_DRAGGING.store(false, Ordering::Release);
                unsafe {
                    let _ = KillTimer(Some(self.control_hwnd), TIMER_SNAP_DRAG_POLL);
                }
                let trace_id = next_trace_id("snap");
                if self
                    .snap_zones
                    .on_move_size_end(hwnd, &self.config, &trace_id)
                {
                    self.schedule_cold_path_trim();
                }
                if self.snap_zones.take_pending_layout_sync() {
                    notify_host_hub_sync(&self.config, &self.config_dir, true, false, &trace_id);
                }
                let muted = self.is_muted();
                let overlay_active = self.quick_switch.is_open()
                    || self.layout_editor.is_open()
                    || self.layout_hub.is_visible();
                let mut did_redraw = self
                    .always_on_top
                    .sync_borders(&self.config, &mut self.gfx, muted);
                did_redraw |= self.focus_border.refresh(
                    &self.config,
                    &mut self.gfx,
                    muted,
                    overlay_active,
                );
                if did_redraw {
                    self.schedule_cold_path_trim();
                }
                self.sync_border_reconcile_timer();
                self.ensure_animation_timer();
            }
            EVENT_OBJECT_SHOW => {
                // 入口层高速顶层门禁：立即短路全系统 WS_CHILD / 非 GA_ROOT 子控件（如 SHELLDLL_DefView），
                // 并检查工作区启动抑制窗口（消除 rememberLastZone / centerNewWindows 对工作区窗口的抢跑移位缩放）。
                if !self.layout_editor.is_open()
                    && is_top_level_window(hwnd)
                    && !is_hwnd_suppressed_by_workspace_launch(hwnd)
                {
                    let trace_id = next_trace_id("show");
                    let snapped = self.snap_zones.on_window_shown(
                        hwnd,
                        &self.config,
                        self.is_muted(),
                        &trace_id,
                    );
                    if !snapped {
                        let _ = self.multi_monitor.maybe_center_new_window(
                            hwnd,
                            &self.config,
                            self.is_muted(),
                            &trace_id,
                        );
                    }
                }
            }
            EVENT_SYSTEM_FOREGROUND
            | EVENT_OBJECT_LOCATIONCHANGE
            | EVENT_OBJECT_DESTROY
            | EVENT_OBJECT_HIDE
            | EVENT_OBJECT_CLOAKED
            | EVENT_SYSTEM_MINIMIZESTART
            | EVENT_SYSTEM_MINIMIZEEND => {
                if event == EVENT_SYSTEM_FOREGROUND && self.config.features.quick_switch {
                    if HOOK_NATIVE_ALT_TAB_SESSION.load(Ordering::Acquire)
                        && !async_key_down(VK_MENU.0)
                        && !async_key_down(VK_LMENU.0)
                        && !async_key_down(VK_RMENU.0)
                    {
                        reset_native_alt_tab_session();
                    }
                    self.quick_switch.record_foreground_hwnd(hwnd);
                    if self.quick_switch.is_visible() {
                        let trace_fg = next_trace_id("qs");
                        if self.quick_switch.on_external_foreground_changed(hwnd, &trace_fg) {
                            HOOK_QS_ALT_SESSION_ACTIVE.store(false, Ordering::Release);
                            self.schedule_cold_path_trim();
                            self.ensure_animation_timer();
                        }
                    }
                }
                if event == EVENT_OBJECT_DESTROY {
                    self.quick_switch.on_window_destroyed(hwnd);
                    self.snap_zones.on_window_destroyed(hwnd);
                    self.multi_monitor.on_window_destroyed(hwnd);
                }
                // 若未启用置顶与焦点边框（仅因 QuickSwitch MRU 挂接前景/销毁事件），立即短路返回保持 0 D2D 渲染开销
                if !self.config.features.always_on_top && !self.config.features.focus_border {
                    return;
                }
                // 目标窗口一旦隐藏、最小化、被 Cloak 或销毁，0ms 瞬隐焦点边框（杜绝微信等托盘窗口残影）
                if matches!(
                    event,
                    EVENT_SYSTEM_MINIMIZESTART
                        | EVENT_OBJECT_HIDE
                        | EVENT_OBJECT_CLOAKED
                        | EVENT_OBJECT_DESTROY
                ) {
                    self.focus_border.on_target_vanished(hwnd);
                }
                // LOCATIONCHANGE 精准过滤：跳过 99% 无关后台窗口噪音，仅跟踪当前焦点窗或置顶窗
                if event == EVENT_OBJECT_LOCATIONCHANGE {
                    let raw = hwnd.0 as isize;
                    let is_focus_win = raw == self.focus_border.current_target_raw()
                        || hwnd == unsafe { GetForegroundWindow() };
                    if !is_focus_win && self.always_on_top.pinned_count() == 0 {
                        return;
                    }
                }
                let muted = self.is_muted();
                let overlay_active = self.quick_switch.is_visible()
                    || self.layout_editor.is_open()
                    || self.layout_hub.is_visible();
                let mut did_redraw = self
                    .always_on_top
                    .sync_borders(&self.config, &mut self.gfx, muted);
                did_redraw |= self.focus_border.refresh(
                    &self.config,
                    &mut self.gfx,
                    muted,
                    overlay_active,
                );
                if did_redraw {
                    self.schedule_cold_path_trim();
                }
                self.sync_border_reconcile_timer();
                self.ensure_animation_timer();
            }
            _ => {}
        }
    }

    fn check_parent_alive(&mut self) {
        if let Some(handle) = self.parent_handle {
            let status = unsafe { WaitForSingleObject(handle, 0) };
            if status == WAIT_OBJECT_0 {
                let trace_id = next_trace_id("parent");
                wk_info!(
                    &trace_id,
                    "watchdog",
                    "parent process exited, shutting down cleanly"
                );
                self.graceful_shutdown(&trace_id);
            }
        }
    }

    fn handle_topology_changed(&mut self, trace_id: &str) {
        if self.shutting_down {
            return;
        }
        wk_debug!(trace_id, "topology", "display or virtual desktop topology changed, healing active layers");
        self.snap_zones.on_topology_changed(&self.config, self.gfx.as_ref());
        self.layout_hub.on_topology_changed(&self.config, self.gfx.as_ref());
        self.layout_editor.on_topology_changed(self.gfx.as_ref());
        self.workspace_capture.on_topology_changed(&self.config, self.gfx.as_ref());
        self.workspace_hub.on_topology_changed(&self.config);
        self.quick_switch.on_topology_changed(&self.config, self.gfx.as_ref());
        let muted = self.is_muted();
        let overlay_active = self.quick_switch.is_open()
            || self.layout_editor.is_open()
            || self.layout_hub.is_visible();
        let mut did_redraw = self
            .always_on_top
            .sync_borders(&self.config, &mut self.gfx, muted);
        did_redraw |= self.focus_border.refresh(
            &self.config,
            &mut self.gfx,
            muted,
            overlay_active,
        );
        if did_redraw {
            self.schedule_cold_path_trim();
        }
        self.ensure_animation_timer();
    }

    fn graceful_shutdown(&mut self, trace_id: &str) {
        if self.shutting_down {
            return;
        }
        self.shutting_down = true;
        HOOK_CONTROL_HWND.store(0, Ordering::Release);
        HOOK_ALT_DRAG_ACTIVE.store(0, Ordering::Release);
        HOOK_SNAP_DRAGGING.store(false, Ordering::Release);
        HOOK_SNAP_OVERLAY_VISIBLE.store(false, Ordering::Release);

        if HOOK_DIAG_SEQ.load(Ordering::Acquire) > 0 {
            wk_debug!(
                trace_id,
                "runtime",
                "shutdown recent hook diag: {}",
                format_recent_hook_diag(32)
            );
        }

        unsafe {
            for timer_id in [
                TIMER_PARENT_WATCH,
                TIMER_COLD_PATH_TRIM,
                TIMER_SLINT_IDLE_PURGE,
                TIMER_SNAP_DRAG_POLL,
                TIMER_ZONES_PREVIEW_HIDE,
                TIMER_BORDER_RECONCILE,
                TIMER_ANIMATION_FRAME,
                TIMER_DISPLAY_CHANGE_DEBOUNCE,
                TIMER_BORDER_PREVIEW_HIDE,
                TIMER_WORKSPACE_PROGRESS_HIDE,
                TIMER_QS_REVEAL,
            ] {
                let _ = KillTimer(Some(self.control_hwnd), timer_id);
            }
            self.anim_timer_active = false;
            self.border_reconcile_timer_active = false;
            if self.wts_session_registered && !self.control_hwnd.0.is_null() {
                let _ = WTSUnRegisterSessionNotification(self.control_hwnd);
                self.wts_session_registered = false;
            }
            if let Some(mut worker) = self.hook_worker.take() {
                worker.shutdown();
            }
            self.kbd_hook_active = false;
            self.mouse_hook_active = false;
            for slot in [
                &mut self.winevent_movesize,
                &mut self.winevent_focus,
                &mut self.winevent_location,
                &mut self.winevent_destroy,
                &mut self.winevent_minimize,
                &mut self.winevent_hide,
                &mut self.winevent_cloaked,
                &mut self.winevent_show,
            ] {
                if let Some(h) = slot.take() {
                    let _ = UnhookWinEvent(h);
                }
            }
            if let Some(h) = self.parent_handle.take() {
                let _ = CloseHandle(h);
            }
        }

        // 彻底恢复全部托盘最小化窗口、透明度与瞬态覆盖层
        self.multi_monitor.restore_all_tray(trace_id);
        emergency_restore_all_tray_windows();
        self.opacity.restore_all();
        self.quick_switch.destroy();
        self.layout_editor.close_discard(trace_id);
        let _ = self.layout_hub.close(trace_id);
        self.workspace_capture.cancel_and_close(trace_id);
        self.workspace_hub.close_and_release(false, trace_id);
        self.workspace_progress.hide_and_destroy();
        self.snap_zones.cancel_and_cleanup();
        self.always_on_top.cleanup_overlays();
        self.focus_border.destroy();
        self.alt_drag.end();
        crate::ui_slint::shutdown_slint_runtime();
        crate::core::input_coherence::shutdown();

        wk_info!(trace_id, "runtime", "graceful shutdown complete");
        flush_logger();

        unsafe {
            if !self.control_hwnd.0.is_null() {
                let _ = DestroyWindow(self.control_hwnd);
            }
            PostQuitMessage(0);
        }
    }
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    if id_object != OBJID_WINDOW.0 || id_child != 0 || hwnd.0.is_null() {
        return;
    }
    RUNTIME.with(|cell| {
        if let Ok(mut borrow) = cell.try_borrow_mut() {
            if let Some(rt) = borrow.as_mut() {
                rt.handle_win_event(event, hwnd);
            }
        }
    });
}

unsafe extern "system" fn control_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT { unsafe {
    let handled = RUNTIME.with(|cell| {
        let Ok(mut borrow) = cell.try_borrow_mut() else {
            return false;
        };
        let Some(rt) = borrow.as_mut() else {
            return false;
        };

        match msg {
            WM_WK_RELOAD_CONFIG => {
                let trace = next_trace_id("reload");
                rt.reload_config(&trace);
                true
            }
            WM_WK_EXECUTE_ACTION => {
                let trace = next_trace_id("act");
                rt.execute_action(wparam.0, lparam.0, &trace);
                true
            }
            WM_WK_SET_MUTED_FLAGS => {
                let trace = next_trace_id("mute");
                rt.set_muted_flags(wparam.0, &trace);
                true
            }
            WM_WK_GRACEFUL_SHUTDOWN | WM_CLOSE => {
                let trace = next_trace_id("exit");
                rt.graceful_shutdown(&trace);
                true
            }
            WM_ENDSESSION => {
                if wparam.0 != 0 {
                    let trace = next_trace_id("exit");
                    rt.graceful_shutdown(&trace);
                }
                true
            }
            WM_QUERYENDSESSION => true,
            WM_WK_INTERNAL_ALT_TAB => {
                if rt.is_muted() || HOOK_NATIVE_ALT_TAB_SESSION.load(Ordering::Acquire) {
                    let _ = KillTimer(Some(hwnd), TIMER_QS_REVEAL);
                    HOOK_QS_ALT_SESSION_ACTIVE.store(false, Ordering::Release);
                    if rt.quick_switch.is_open() {
                        let trace = next_trace_id("qs");
                        rt.quick_switch.close_and_release(&trace);
                        rt.schedule_cold_path_trim();
                        rt.ensure_animation_timer();
                    }
                } else {
                    let trace = next_trace_id("qs");
                    let reverse = wparam.0 != 0;
                    let same_app = lparam.0 != 0;
                    rt.cancel_slint_idle_purge();
                    if same_app {
                        rt.quick_switch
                            .on_same_app_step(reverse, &rt.config, rt.gfx.as_ref(), &trace);
                    } else {
                        let tray_list = rt.multi_monitor.list_tray_windows();
                        rt.quick_switch.on_alt_tab_step(
                            reverse,
                            &tray_list,
                            &rt.config,
                            rt.gfx.as_ref(),
                            &trace,
                        );
                    }
                    if rt.quick_switch.is_pending_reveal() {
                        let _ = SetTimer(Some(hwnd), TIMER_QS_REVEAL, QS_REVEAL_DELAY_MS, None);
                    } else {
                        let _ = KillTimer(Some(hwnd), TIMER_QS_REVEAL);
                        if !rt.quick_switch.is_open() {
                            HOOK_QS_ALT_SESSION_ACTIVE.store(false, Ordering::Release);
                        }
                    }
                    rt.ensure_animation_timer();
                }
                true
            }
            WM_WK_INTERNAL_ALT_RELEASED => {
                let _ = KillTimer(Some(hwnd), TIMER_QS_REVEAL);
                let trace = next_trace_id("qs");
                match rt.quick_switch.on_alt_released(&trace) {
                    QuickSwitchDelegatedAction::Closed => {
                        HOOK_QS_ALT_SESSION_ACTIVE.store(false, Ordering::Release);
                        rt.schedule_cold_path_trim();
                    }
                    QuickSwitchDelegatedAction::RestoreTrayWindowAndClose(raw) => {
                        HOOK_QS_ALT_SESSION_ACTIVE.store(false, Ordering::Release);
                        let _ = rt
                            .multi_monitor
                            .restore_by_hwnd(HWND(raw as *mut c_void), &trace);
                        rt.schedule_cold_path_trim();
                    }
                    _ => {}
                }
                rt.ensure_animation_timer();
                true
            }
            WM_WK_INTERNAL_QS_KEY => {
                let trace = next_trace_id("qs");
                let vk = wparam.0 as u16;
                let mod_mask = lparam.0 as u32;
                let action = rt
                    .quick_switch
                    .handle_hook_key(vk, mod_mask, &rt.config, &trace);
                if !rt.quick_switch.is_pending_reveal() {
                    let _ = KillTimer(Some(hwnd), TIMER_QS_REVEAL);
                }
                match action {
                    QuickSwitchDelegatedAction::Closed => {
                        HOOK_QS_ALT_SESSION_ACTIVE.store(false, Ordering::Release);
                        rt.schedule_cold_path_trim();
                    }
                    QuickSwitchDelegatedAction::RestoreTrayWindowAndClose(raw) => {
                        HOOK_QS_ALT_SESSION_ACTIVE.store(false, Ordering::Release);
                        let _ = rt
                            .multi_monitor
                            .restore_by_hwnd(HWND(raw as *mut c_void), &trace);
                        rt.schedule_cold_path_trim();
                    }
                    _ => {}
                }
                rt.ensure_animation_timer();
                true
            }
            WM_WK_INTERNAL_QS_OUTSIDE_CLICK => {
                if rt.quick_switch.is_visible() {
                    let x = (wparam.0 as u32) as i32;
                    let y = lparam.0 as i32;
                    let trace = next_trace_id("qs");
                    if rt.quick_switch.handle_outside_mouse_click(x, y, &trace) {
                        HOOK_QS_ALT_SESSION_ACTIVE.store(false, Ordering::Release);
                        rt.schedule_cold_path_trim();
                        rt.ensure_animation_timer();
                    }
                }
                true
            }
            WM_WK_INTERNAL_SLINT_EVENT => {
                for ev in crate::ui_slint::drain_slint_events() {
                    match &ev {
                        crate::ui_slint::SlintUiEvent::QsSelectRow(_)
                        | crate::ui_slint::SlintUiEvent::QsActivateRow(_)
                        | crate::ui_slint::SlintUiEvent::QsCloseRow(_)
                        | crate::ui_slint::SlintUiEvent::QsFilterChanged(_)
                        | crate::ui_slint::SlintUiEvent::QsClearFilter
                        | crate::ui_slint::SlintUiEvent::QsSearchEngaged
                        | crate::ui_slint::SlintUiEvent::QsAction(_)
                        | crate::ui_slint::SlintUiEvent::QsKeyCommand { .. }
                        | crate::ui_slint::SlintUiEvent::QsDismissed
                        | crate::ui_slint::SlintUiEvent::QsBoundsChanged { .. } => {
                            let trace = next_trace_id("qs");
                            let action = rt.quick_switch.handle_slint_event(
                                &ev,
                                &mut rt.config,
                                &rt.config_dir,
                                &trace,
                            );
                            match action {
                                QuickSwitchDelegatedAction::None => {}
                                QuickSwitchDelegatedAction::Closed => {
                                    HOOK_QS_ALT_SESSION_ACTIVE.store(false, Ordering::Release);
                                    rt.schedule_cold_path_trim();
                                }
                                QuickSwitchDelegatedAction::TogglePinWindow(raw) => {
                                    let target = HWND(raw as *mut c_void);
                                    let outcome = rt.always_on_top.toggle_window(
                                        target,
                                        &rt.config,
                                        &mut rt.gfx,
                                        &trace,
                                    );
                                    if outcome != AlwaysOnTopToggleOutcome::Ignored {
                                        notify_host_always_on_top_result(target, outcome, &trace);
                                    }
                                    rt.sync_border_reconcile_timer();
                                    rt.ensure_animation_timer();
                                    rt.quick_switch.refresh_theme_if_open(&rt.config);
                                    rt.schedule_cold_path_trim();
                                }
                                QuickSwitchDelegatedAction::MoveWindowToNextZone(raw) => {
                                    let _guard = ActionTargetOverrideGuard::enter(Some(HWND(
                                        raw as *mut c_void,
                                    )));
                                    let _ = rt.snap_zones.move_foreground_relative(
                                        1,
                                        &rt.config,
                                        &trace,
                                    );
                                }
                                QuickSwitchDelegatedAction::MinimizeWindowToTray(raw) => {
                                    let _ = rt.multi_monitor.minimize_hwnd_to_tray(
                                        HWND(raw as *mut c_void),
                                        &rt.config,
                                        &trace,
                                    );
                                }
                                QuickSwitchDelegatedAction::RestoreTrayWindowAndClose(raw) => {
                                    HOOK_QS_ALT_SESSION_ACTIVE.store(false, Ordering::Release);
                                    let _ = rt
                                        .multi_monitor
                                        .restore_by_hwnd(HWND(raw as *mut c_void), &trace);
                                    rt.schedule_cold_path_trim();
                                }
                            }
                            rt.ensure_animation_timer();
                        }
                        crate::ui_slint::SlintUiEvent::HubSelectMonitor(_)
                        | crate::ui_slint::SlintUiEvent::HubSelectDesktop(_)
                        | crate::ui_slint::SlintUiEvent::HubSelectLayout(_)
                        | crate::ui_slint::SlintUiEvent::HubOpenTemplateEditor(_)
                        | crate::ui_slint::SlintUiEvent::HubCustomMenuAction { .. }
                        | crate::ui_slint::SlintUiEvent::HubOpenCreateModal
                        | crate::ui_slint::SlintUiEvent::HubDraftPreviewChanged { .. }
                        | crate::ui_slint::SlintUiEvent::HubModalSave { .. }
                        | crate::ui_slint::SlintUiEvent::HubModalCancel
                        | crate::ui_slint::SlintUiEvent::HubModalDuplicate
                        | crate::ui_slint::SlintUiEvent::HubModalDelete
                        | crate::ui_slint::SlintUiEvent::HubModalOpenFullscreenZones
                        | crate::ui_slint::SlintUiEvent::HubCreateConfirm { .. }
                        | crate::ui_slint::SlintUiEvent::HubClosed => {
                            let trace = next_trace_id("hub");
                            rt.ensure_gfx();
                            match rt.layout_hub.handle_slint_event(
                                &ev,
                                &mut rt.config,
                                &rt.config_dir,
                                rt.gfx.as_ref(),
                                &trace,
                            ) {
                                HubEventOutcome::None | HubEventOutcome::ConfigMutated => {}
                                HubEventOutcome::Closed => {
                                    let muted = rt.is_muted();
                                    let qs_open = rt.quick_switch.is_open();
                                    rt.focus_border.refresh(
                                        &rt.config,
                                        &mut rt.gfx,
                                        muted,
                                        qs_open,
                                    );
                                    rt.schedule_cold_path_trim();
                                }
                                HubEventOutcome::LaunchFullEditor(req) => {
                                    rt.ensure_gfx();
                                    let _ = rt.layout_editor.open(
                                        req,
                                        &rt.config,
                                        rt.gfx.as_ref(),
                                        &trace,
                                    );
                                }
                            }
                        }
                        crate::ui_slint::SlintUiEvent::CaptureConfirm => {
                            let trace = next_trace_id("cap");
                            let closed = rt.workspace_capture.handle_slint_decision(
                                true,
                                &rt.config,
                                &rt.config_dir,
                                &trace,
                            );
                            if closed {
                                let muted = rt.is_muted();
                                let qs_open = rt.quick_switch.is_open();
                                rt.focus_border.refresh(
                                    &rt.config,
                                    &mut rt.gfx,
                                    muted,
                                    qs_open,
                                );
                                rt.schedule_cold_path_trim();
                            }
                        }
                        crate::ui_slint::SlintUiEvent::CaptureCancel => {
                            let trace = next_trace_id("cap");
                            let closed = rt.workspace_capture.handle_slint_decision(
                                false,
                                &rt.config,
                                &rt.config_dir,
                                &trace,
                            );
                            if closed {
                                let muted = rt.is_muted();
                                let overlay_open = rt.quick_switch.is_open() || rt.workspace_hub.is_open();
                                rt.focus_border.refresh(
                                    &rt.config,
                                    &mut rt.gfx,
                                    muted,
                                    overlay_open,
                                );
                                rt.schedule_cold_path_trim();
                            }
                        }
                        crate::ui_slint::SlintUiEvent::WsHubSelectTab(_)
                        | crate::ui_slint::SlintUiEvent::WsHubSelectRow(_)
                        | crate::ui_slint::SlintUiEvent::WsHubActivateRow { .. }
                        | crate::ui_slint::SlintUiEvent::WsHubLaunchWorkspace(_)
                        | crate::ui_slint::SlintUiEvent::WsHubFilterChanged(_)
                        | crate::ui_slint::SlintUiEvent::WsHubClearFilter
                        | crate::ui_slint::SlintUiEvent::WsHubKeyCommand { .. }
                        | crate::ui_slint::SlintUiEvent::WsHubRequestCapture
                        | crate::ui_slint::SlintUiEvent::WsHubRequestManage
                        | crate::ui_slint::SlintUiEvent::WsHubTogglePin
                        | crate::ui_slint::SlintUiEvent::WsHubBoundsChanged { .. }
                        | crate::ui_slint::SlintUiEvent::WsHubFocusLost
                        | crate::ui_slint::SlintUiEvent::WsHubDismissed => {
                            let trace = next_trace_id("wshub");
                            match rt.workspace_hub.handle_slint_event(&ev, &rt.config, &trace) {
                                WorkspaceHubOutcome::None => {}
                                WorkspaceHubOutcome::Closed => {
                                    rt.schedule_cold_path_trim();
                                }
                                WorkspaceHubOutcome::LaunchWorkspace { workspace_id } => {
                                    if let Some(profile) = rt
                                        .config
                                        .workspaces
                                        .items
                                        .iter()
                                        .find(|w| w.id == workspace_id)
                                        .cloned()
                                    {
                                        launch_workspace_async(
                                            profile,
                                            rt.config.clone(),
                                            rt.control_hwnd,
                                            trace,
                                        );
                                    }
                                    if !rt.workspace_hub.is_open() {
                                        rt.schedule_cold_path_trim();
                                    }
                                }
                                WorkspaceHubOutcome::LaunchSingleItem {
                                    entry,
                                    mode,
                                    keep_hub_open,
                                } => {
                                    launch_single_workspace_item_async(
                                        entry,
                                        rt.config.clone(),
                                        rt.control_hwnd,
                                        mode,
                                        trace,
                                    );
                                    if !keep_hub_open {
                                        rt.schedule_cold_path_trim();
                                    }
                                }
                                WorkspaceHubOutcome::JumpFileDialog {
                                    dialog_hwnd,
                                    folder_path,
                                } => {
                                    let _ = notify_host_workspace_dialog_jump(
                                        &rt.config_dir,
                                        dialog_hwnd,
                                        &folder_path,
                                        &trace,
                                    );
                                    rt.schedule_cold_path_trim();
                                }
                                WorkspaceHubOutcome::StartWorkspaceCapture => {
                                    rt.cancel_slint_idle_purge();
                                    rt.ensure_gfx();
                                    let req = StartCaptureRequest {
                                        workspace_id: None,
                                        restore_settings_hwnd: None,
                                        ui_lang: rt.config.ui_lang.clone(),
                                    };
                                    let _ = rt.workspace_capture.start(
                                        req,
                                        &rt.config,
                                        rt.gfx.as_ref(),
                                        &trace,
                                    );
                                }
                                WorkspaceHubOutcome::OpenWorkspaceManager => {
                                    let _ = notify_host_open_workspace_manager(&trace);
                                    rt.schedule_cold_path_trim();
                                }
                            }
                        }
                    }
                }
                true
            }
            WM_WK_INTERNAL_ALT_DRAG_EVENT => {
                let (x, y) = unpack_point_i64(ALT_DRAG_LATEST_PT.load(Ordering::Acquire));
                match wparam.0 {
                    ALT_DRAG_EVT_BEGIN_MOVE => {
                        let trace = next_trace_id("drag");
                        if !rt.alt_drag.begin(false, x, y, &rt.config, &trace) {
                            HOOK_ALT_DRAG_ACTIVE.store(0, Ordering::Release);
                        } else if rt.config.alt_drag.snap_to_zones && rt.config.features.snap_zones {
                            if let Some(moved_hwnd) = rt.alt_drag.active_move_hwnd() {
                                if rt.snap_zones.on_move_size_start(
                                    moved_hwnd,
                                    &rt.config,
                                    rt.is_muted(),
                                ) {
                                    HOOK_SNAP_DRAGGING.store(true, Ordering::Release);
                                    let _ = SetTimer(
                                        Some(rt.control_hwnd),
                                        TIMER_SNAP_DRAG_POLL,
                                        SNAP_DRAG_POLL_INTERVAL_MS,
                                        None,
                                    );
                                }
                            }
                        }
                    }
                    ALT_DRAG_EVT_BEGIN_RESIZE => {
                        let trace = next_trace_id("drag");
                        if !rt.alt_drag.begin(true, x, y, &rt.config, &trace) {
                            HOOK_ALT_DRAG_ACTIVE.store(0, Ordering::Release);
                        }
                    }
                    ALT_DRAG_EVT_MOVE_TICK => {
                        ALT_DRAG_MOVE_PENDING.store(false, Ordering::Release);
                        let (nx, ny) = unpack_point_i64(ALT_DRAG_LATEST_PT.load(Ordering::Acquire));
                        rt.alt_drag.update(nx, ny);
                    }
                    ALT_DRAG_EVT_END => {
                        if let Some(moved_hwnd) = rt.alt_drag.end() {
                            if rt.snap_zones.is_dragging() {
                                HOOK_SNAP_DRAGGING.store(false, Ordering::Release);
                                let _ = KillTimer(Some(rt.control_hwnd), TIMER_SNAP_DRAG_POLL);
                                let trace = next_trace_id("snap");
                                if rt.snap_zones.on_move_size_end(moved_hwnd, &rt.config, &trace) {
                                    rt.schedule_cold_path_trim();
                                }
                                if rt.snap_zones.take_pending_layout_sync() {
                                    notify_host_hub_sync(&rt.config, &rt.config_dir, true, false, &trace);
                                }
                            }
                        }
                    }
                    _ => {}
                }
                true
            }
            WM_WK_INTERNAL_OPACITY_WHEEL => {
                let trace = next_trace_id("opac");
                let delta = lparam.0 as i16;
                let _ = rt
                    .opacity
                    .adjust_under_cursor(delta, &rt.config, &trace);
                true
            }
            WM_WK_INTERNAL_SNAP_RIGHT_CLICK => {
                rt.snap_zones.on_right_click_during_drag();
                true
            }
            WM_WK_INTERNAL_SNAP_CYCLE_LAYOUT => {
                let step = lparam.0 as i32;
                let trace = next_trace_id("snap");
                if rt
                    .snap_zones
                    .cycle_layout_during_drag(step, &mut rt.config, &trace)
                    .is_some()
                {
                    rt.ensure_gfx();
                    rt.snap_zones
                        .on_drag_tick(&rt.config, rt.gfx.as_ref(), rt.is_muted());
                }
                true
            }
            WM_WK_INTERNAL_TRAY_CALLBACK => {
                let trace = next_trace_id("tray");
                let uid = wparam.0 as u32;
                let mouse_msg = (lparam.0 as u32) & 0xFFFF;
                rt.multi_monitor.handle_tray_callback(
                    uid,
                    mouse_msg,
                    rt.config.resolved_language(),
                    &trace,
                );
                true
            }
            WM_WK_INTERNAL_WORKSPACE_PROGRESS => {
                let trace = next_trace_id("ws");
                for ev in drain_workspace_runtime_events() {
                    match ev {
                        WorkspaceRuntimeEvent::BindSnapLayout {
                            monitor_id,
                            desktop_id,
                            layout_id,
                        } => {
                            rt.config.snap_zones.bind_monitor_layout(
                                &monitor_id,
                                &desktop_id,
                                &layout_id,
                            );
                            notify_host_hub_sync(&rt.config, &rt.config_dir, true, false, &trace);
                        }
                        WorkspaceRuntimeEvent::MinimizeWindowToTray { hwnd_raw } => {
                            let target = HWND(hwnd_raw as *mut c_void);
                            let _ = rt
                                .multi_monitor
                                .minimize_hwnd_to_tray(target, &rt.config, &trace);
                        }
                        WorkspaceRuntimeEvent::ApplySceneWindowState {
                            hwnd_raw,
                            always_on_top,
                            opacity_percent,
                        } => {
                            let target = HWND(hwnd_raw as *mut c_void);
                            if always_on_top {
                                let _ = rt.always_on_top.ensure_pinned_hwnd(
                                    target,
                                    &rt.config,
                                    &mut rt.gfx,
                                    &trace,
                                );
                                rt.sync_border_reconcile_timer();
                                rt.ensure_animation_timer();
                                rt.schedule_cold_path_trim();
                            }
                            if opacity_percent < 100 {
                                let _ = rt.opacity.set_window_percent(
                                    target,
                                    opacity_percent,
                                    &rt.config,
                                    &trace,
                                );
                            }
                        }
                        WorkspaceRuntimeEvent::Progress {
                            workspace_name,
                            placed,
                            total,
                            collapsed_screens,
                            finished,
                        } => {
                            rt.cancel_slint_idle_purge();
                            rt.ensure_gfx();
                            rt.workspace_progress.show_progress(
                                &workspace_name,
                                placed,
                                total,
                                collapsed_screens,
                                finished,
                                &rt.config,
                                rt.gfx.as_ref(),
                            );
                            if finished {
                                let _ = SetTimer(
                                    Some(hwnd),
                                    TIMER_WORKSPACE_PROGRESS_HIDE,
                                    1600,
                                    None,
                                );
                            }
                        }
                    }
                }
                true
            }
            WM_WK_INTERNAL_WORKSPACE_DONE => {
                if rt.workspace_hub.is_open() {
                    rt.workspace_hub.on_single_launch_completed();
                } else {
                    rt.schedule_cold_path_trim();
                }
                true
            }
            WM_WK_INTERNAL_EDITOR_EVENT => {
                let trace = next_trace_id("edit");
                match rt.layout_editor.handle_event(
                    wparam.0,
                    lparam.0,
                    &mut rt.config,
                    &rt.config_dir,
                    rt.gfx.as_ref(),
                    &trace,
                ) {
                    EditorCloseOutcome::StillOpen => {}
                    EditorCloseOutcome::Closed { return_to_hub, .. } => {
                        HOOK_SNAP_HAS_MULTIPLE_LAYOUTS.store(
                            rt.config.snap_zones.has_multiple_cyclable_layouts(),
                            Ordering::Release,
                        );
                        if return_to_hub && rt.layout_hub.is_open() {
                            rt.ensure_gfx();
                            rt.layout_hub.resume_from_editor(&rt.config, rt.gfx.as_ref());
                        } else {
                            let muted = rt.is_muted();
                            let qs_open = rt.quick_switch.is_open();
                            rt.focus_border.refresh(
                                &rt.config,
                                &mut rt.gfx,
                                muted,
                                qs_open,
                            );
                            rt.schedule_cold_path_trim();
                        }
                    }
                }
                true
            }
            WM_POWERBROADCAST => {
                let pbt = wparam.0 as u32;
                if pbt == PBT_APMRESUMEAUTOMATIC
                    || pbt == PBT_APMRESUMESUSPEND
                    || pbt == PBT_APMRESUMECRITICAL
                {
                    let trace = next_trace_id("pwr");
                    rt.reinstall_input_hooks("power_resume", &trace);
                }
                false
            }
            WM_WTSSESSION_CHANGE => {
                let event = wparam.0 as u32;
                if event == WTS_SESSION_LOCK {
                    clear_hook_phys_mods();
                } else if event == WTS_SESSION_UNLOCK
                    || event == WTS_SESSION_LOGON
                    || event == WTS_CONSOLE_CONNECT
                    || event == WTS_REMOTE_CONNECT
                {
                    let trace = next_trace_id("wts");
                    rt.reinstall_input_hooks("wts_session_resume", &trace);
                }
                true
            }
            WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
                let _ = SetTimer(
                    Some(hwnd),
                    TIMER_DISPLAY_CHANGE_DEBOUNCE,
                    DISPLAY_CHANGE_DEBOUNCE_MS,
                    None,
                );
                false
            }
            WM_TIMER => {
                match wparam.0 {
                    TIMER_PARENT_WATCH => {
                        let now_inst = Instant::now();
                        let now_wall = SystemTime::now();
                        let inst_jump = now_inst
                            .saturating_duration_since(rt.last_watch_instant)
                            .as_secs()
                            > HOOK_WATCH_CLOCK_JUMP_SECS;
                        let wall_jump = now_wall
                            .duration_since(rt.last_watch_wall)
                            .map(|d| d.as_secs() > HOOK_WATCH_CLOCK_JUMP_SECS)
                            .unwrap_or(false);
                        rt.last_watch_instant = now_inst;
                        rt.last_watch_wall = now_wall;
                        if inst_jump || wall_jump {
                            let trace = next_trace_id("watch");
                            rt.reinstall_input_hooks("clock_jump", &trace);
                        }
                        if HOOK_NATIVE_ALT_TAB_SESSION.load(Ordering::Acquire)
                            && !async_key_down(VK_MENU.0)
                            && !async_key_down(VK_LMENU.0)
                            && !async_key_down(VK_RMENU.0)
                        {
                            clear_stale_phys_alt_bits();
                        }
                        rt.check_parent_alive();
                        rt.multi_monitor.prune_closed_tray_windows();
                    }
                    TIMER_DISPLAY_CHANGE_DEBOUNCE => {
                        let _ = KillTimer(Some(hwnd), TIMER_DISPLAY_CHANGE_DEBOUNCE);
                        let trace = next_trace_id("topo");
                        rt.handle_topology_changed(&trace);
                    }
                    TIMER_COLD_PATH_TRIM => {
                        let _ = KillTimer(Some(hwnd), TIMER_COLD_PATH_TRIM);
                        // 仅在真正处于冷态（未拖拽、未开启速切卡片、未开启布局管理器/编辑器/工作区捕获、无活跃动效）时释放 D2D 工厂并收缩工作集
                        if !rt.quick_switch.is_open()
                            && !rt.layout_editor.is_open()
                            && !rt.layout_hub.is_open()
                            && !rt.workspace_capture.is_open()
                            && !rt.workspace_hub.is_open()
                            && !rt.snap_zones.is_dragging()
                            && !rt.alt_drag.is_active()
                            && !rt.anim_timer_active
                        {
                            rt.gfx = None;
                            trim_working_set_cold_path();
                        }
                    }
                    TIMER_QS_REVEAL => {
                        let _ = KillTimer(Some(hwnd), TIMER_QS_REVEAL);
                        if rt.quick_switch.is_pending_reveal() {
                            let trace = next_trace_id("qs");
                            if rt.is_muted() || HOOK_NATIVE_ALT_TAB_SESSION.load(Ordering::Acquire) {
                                rt.quick_switch.close_and_release(&trace);
                                HOOK_QS_ALT_SESSION_ACTIVE.store(false, Ordering::Release);
                                rt.schedule_cold_path_trim();
                                rt.ensure_animation_timer();
                            } else {
                                let alt_still_down = async_key_down(VK_MENU.0)
                                    || (HOOK_PHYS_MODS.load(Ordering::Acquire)
                                        & (PHYS_MOD_LALT | PHYS_MOD_RALT))
                                        != 0;
                                if alt_still_down {
                                    let _ = rt.quick_switch.reveal_pending_card(&rt.config, &trace);
                                    rt.ensure_animation_timer();
                                } else {
                                    // 物理 Alt 已在 120ms 内抬起但释放事件未先达 -> 立即无闪直切兜底
                                    match rt.quick_switch.on_alt_released(&trace) {
                                        QuickSwitchDelegatedAction::Closed => {
                                            HOOK_QS_ALT_SESSION_ACTIVE.store(false, Ordering::Release);
                                            rt.schedule_cold_path_trim();
                                        }
                                        QuickSwitchDelegatedAction::RestoreTrayWindowAndClose(raw) => {
                                            HOOK_QS_ALT_SESSION_ACTIVE.store(false, Ordering::Release);
                                            let _ = rt
                                                .multi_monitor
                                                .restore_by_hwnd(HWND(raw as *mut c_void), &trace);
                                            rt.schedule_cold_path_trim();
                                        }
                                        _ => {}
                                    }
                                }
                            }
                        }
                    }
                    TIMER_SLINT_IDLE_PURGE => {
                        let _ = KillTimer(Some(hwnd), TIMER_SLINT_IDLE_PURGE);
                        // 闲置 25s 且全部 Slint 窗口均已关闭 -> 彻底 Drop 窗口池释放 16~32MB 软件渲染大帧缓冲
                        if !rt.quick_switch.is_open()
                            && !rt.layout_editor.is_open()
                            && !rt.layout_hub.is_open()
                            && !rt.workspace_capture.is_open()
                            && !rt.workspace_hub.is_open()
                            && !rt.workspace_progress.is_visible()
                        {
                            crate::ui_slint::purge_idle_windows();
                            if !rt.snap_zones.is_dragging()
                                && !rt.alt_drag.is_active()
                                && !rt.anim_timer_active
                            {
                                rt.gfx = None;
                                trim_working_set_cold_path();
                            }
                        }
                    }
                    TIMER_BORDER_PREVIEW_HIDE => {
                        let _ = KillTimer(Some(hwnd), TIMER_BORDER_PREVIEW_HIDE);
                        rt.focus_border.hide();
                        if rt.config.features.focus_border && !rt.is_muted() {
                            let qs_open = rt.quick_switch.is_open();
                            rt.focus_border.refresh(
                                &rt.config,
                                &mut rt.gfx,
                                false,
                                qs_open,
                            );
                        }
                        rt.schedule_cold_path_trim();
                    }
                    TIMER_WORKSPACE_PROGRESS_HIDE => {
                        let _ = KillTimer(Some(hwnd), TIMER_WORKSPACE_PROGRESS_HIDE);
                        rt.workspace_progress.hide_and_destroy();
                        rt.schedule_cold_path_trim();
                    }
                    TIMER_SNAP_DRAG_POLL => {
                        rt.ensure_gfx();
                        rt.snap_zones
                            .on_drag_tick(&rt.config, rt.gfx.as_ref(), rt.is_muted());
                    }
                    TIMER_ZONES_PREVIEW_HIDE => {
                        let _ = KillTimer(Some(hwnd), TIMER_ZONES_PREVIEW_HIDE);
                        rt.snap_zones.hide_preview_overlay();
                        rt.schedule_cold_path_trim();
                    }
                    TIMER_BORDER_RECONCILE => {
                        if !rt.config.features.focus_border && rt.always_on_top.pinned_count() == 0 {
                            rt.sync_border_reconcile_timer();
                        } else {
                            // 绝不无条件调用 rt.ensure_gfx()：仅在真正需要像素重绘时才内部按需重建 SharedGraphics，
                            // 杜绝 120ms 巡检把刚被冷路径释放的 D2D/DWrite/WIC 工厂立刻反向拉回内存。
                            let muted = rt.is_muted();
                            let overlay_active = rt.quick_switch.is_open()
                                || rt.layout_editor.is_open()
                                || rt.layout_hub.is_visible()
                                || rt.workspace_hub.is_open();
                            let mut did_redraw = rt
                                .always_on_top
                                .sync_borders(&rt.config, &mut rt.gfx, muted);
                            did_redraw |= rt.focus_border.refresh(
                                &rt.config,
                                &mut rt.gfx,
                                muted,
                                overlay_active,
                            );
                            if did_redraw {
                                rt.schedule_cold_path_trim();
                            }
                            rt.sync_border_reconcile_timer();
                            rt.ensure_animation_timer();
                        }
                    }
                    TIMER_ANIMATION_FRAME => {
                        match rt.quick_switch.tick_alt_release_watchdog() {
                            QuickSwitchDelegatedAction::Closed => {
                                HOOK_QS_ALT_SESSION_ACTIVE.store(false, Ordering::Release);
                                rt.schedule_cold_path_trim();
                            }
                            QuickSwitchDelegatedAction::RestoreTrayWindowAndClose(raw) => {
                                HOOK_QS_ALT_SESSION_ACTIVE.store(false, Ordering::Release);
                                let trace = next_trace_id("qs");
                                let _ = rt
                                    .multi_monitor
                                    .restore_by_hwnd(HWND(raw as *mut c_void), &trace);
                                rt.schedule_cold_path_trim();
                            }
                            _ => {}
                        }
                        let muted = rt.is_muted();
                        let overlay_active = rt.quick_switch.is_open()
                            || rt.layout_editor.is_open()
                            || rt.layout_hub.is_visible()
                            || rt.workspace_hub.is_open();
                        let qs_more = rt.quick_switch.tick_animation(&rt.config, rt.gfx.as_ref());
                        let sz_more = rt.snap_zones.tick_animation(&rt.config, rt.gfx.as_ref());
                        let aot_more = rt.always_on_top.tick_animation(
                            &rt.config,
                            &mut rt.gfx,
                            muted,
                        );
                        let fb_more = rt.focus_border.tick_animation(
                            &rt.config,
                            &mut rt.gfx,
                            muted,
                            overlay_active,
                        );
                        if !qs_more && !sz_more && !aot_more && !fb_more {
                            let _ = KillTimer(Some(hwnd), TIMER_ANIMATION_FRAME);
                            rt.anim_timer_active = false;
                            if rt.gfx.is_some() {
                                rt.schedule_cold_path_trim();
                            }
                        }
                    }
                    _ => {}
                }
                true
            }
            m if m != 0 && m == WM_TASKBAR_CREATED.load(Ordering::Acquire) => {
                let trace = next_trace_id("tray");
                rt.multi_monitor.on_taskbar_created(&trace);
                true
            }
            _ => false,
        }
    });

    if handled {
        if msg == WM_QUERYENDSESSION {
            LRESULT(1)
        } else {
            LRESULT(0)
        }
    } else {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}}

// ─────────────────────────────────────────────────────────────────────────────
// 3. CLI 参数解析与一次性模式实现
// ─────────────────────────────────────────────────────────────────────────────

enum CliMode {
    Managed {
        config_path: PathBuf,
        parent_pid: Option<u32>,
        isolated: bool,
    },
    DumpMonitors {
        out_path: PathBuf,
    },
    CaptureWorkspace {
        out_path: PathBuf,
        config_path: Option<PathBuf>,
    },
    ImportPowerToys {
        out_path: PathBuf,
        source_path: Option<PathBuf>,
    },
    SelfTest {
        out_path: Option<PathBuf>,
    },
}

fn parse_cli_args() -> Result<CliMode, String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut managed = false;
    let mut isolated = false;
    let mut config_path: Option<PathBuf> = None;
    let mut parent_pid: Option<u32> = None;
    let mut dump_monitors: Option<PathBuf> = None;
    let mut capture_workspace: Option<PathBuf> = None;
    let mut import_powertoys: Option<PathBuf> = None;
    let mut source_path: Option<PathBuf> = None;
    let mut self_test = false;
    let mut self_test_out: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--managed" => managed = true,
            "--isolated" => isolated = true,
            "--self-test" => {
                self_test = true;
                if let Some(next) = args.get(i + 1) {
                    if !next.starts_with("--") {
                        i += 1;
                        self_test_out = Some(PathBuf::from(next));
                    }
                }
            }
            "--config" => {
                i += 1;
                let val = args.get(i).ok_or("--config requires a path")?;
                config_path = Some(PathBuf::from(val));
            }
            "--parent-pid" => {
                i += 1;
                let val = args.get(i).ok_or("--parent-pid requires a pid")?;
                parent_pid = val.parse::<u32>().ok();
            }
            "--dump-monitors" => {
                i += 1;
                let val = args.get(i).ok_or("--dump-monitors requires output path")?;
                dump_monitors = Some(PathBuf::from(val));
            }
            "--capture-workspace" => {
                i += 1;
                let val = args
                    .get(i)
                    .ok_or("--capture-workspace requires output path")?;
                capture_workspace = Some(PathBuf::from(val));
            }
            "--import-powertoys" => {
                i += 1;
                let val = args
                    .get(i)
                    .ok_or("--import-powertoys requires output path")?;
                import_powertoys = Some(PathBuf::from(val));
            }
            "--source" => {
                i += 1;
                let val = args.get(i).ok_or("--source requires a path")?;
                source_path = Some(PathBuf::from(val));
            }
            _ => {}
        }
        i += 1;
    }

    if self_test {
        return Ok(CliMode::SelfTest {
            out_path: self_test_out,
        });
    }
    if let Some(out_path) = dump_monitors {
        return Ok(CliMode::DumpMonitors { out_path });
    }
    if let Some(out_path) = capture_workspace {
        return Ok(CliMode::CaptureWorkspace {
            out_path,
            config_path,
        });
    }
    if let Some(out_path) = import_powertoys {
        return Ok(CliMode::ImportPowerToys {
            out_path,
            source_path,
        });
    }
    if managed {
        let cfg = config_path.ok_or("--managed requires --config <path>")?;
        return Ok(CliMode::Managed {
            config_path: cfg,
            parent_pid,
            isolated,
        });
    }
    Err("missing mode flag (--managed | --dump-monitors | --capture-workspace | --import-powertoys | --self-test)".to_string())
}

fn load_config_for_one_shot_capture(
    explicit_config: Option<&Path>,
    out_path: &Path,
) -> WindowKitConfig {
    if let Some(p) = explicit_config {
        if let Ok(cfg) = WindowKitConfig::load_from_file(p) {
            return cfg;
        }
    }
    if let Some(parent) = out_path.parent() {
        for name in ["window_kit_runtime.json", "window_kit_config.json"] {
            let candidate = parent.join(name);
            if candidate.is_file() {
                if let Ok(cfg) = WindowKitConfig::load_from_file(&candidate) {
                    return cfg;
                }
            }
        }
    }
    if let Some(base) = tools3000_win32_shell::resolve_tools3000_data_dir() {
        for name in ["window_kit_runtime.json", "window_kit_config.json"] {
            let candidate = base.join(name);
            if candidate.is_file() {
                if let Ok(cfg) = WindowKitConfig::load_from_file(&candidate) {
                    return cfg;
                }
            }
        }
    }
    WindowKitConfig::default()
}

fn resolve_log_dir(cfg: &WindowKitConfig, config_path: &Path) -> PathBuf {
    if !cfg.log_dir.trim().is_empty() {
        PathBuf::from(cfg.log_dir.trim())
    } else {
        config_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
    }
}

fn run_import_powertoys(out_path: &Path, explicit_source: Option<&Path>) -> Result<(), String> {
    let source = match explicit_source {
        Some(p) => p.to_path_buf(),
        None => default_powertoys_layouts_path().unwrap_or_else(|| {
            PathBuf::from(r"Microsoft\PowerToys\FancyZones\custom-layouts.json")
        }),
    };
    let source_str = source.to_string_lossy().to_string();

    if !source.is_file() {
        if explicit_source.is_some() {
            return Err(format!("source file not found: {source_str}"));
        }
        let mut empty = serialize_imported_layouts(&source_str, &[]);
        empty.insert("notFound", crate::core::json::JsonValue::Bool(true));
        return write_text_file_atomic(out_path, &empty.to_string_pretty());
    }

    let raw = std::fs::read_to_string(&source)
        .map_err(|e| format!("failed to read PowerToys layouts '{source_str}': {e}"))?;
    let layouts = import_powertoys_fancyzones_str(&raw)?;
    let out_json = serialize_imported_layouts(&source_str, &layouts);
    write_text_file_atomic(out_path, &out_json.to_string_pretty())
}

fn run_self_test(out_path: Option<&Path>) -> i32 {
    let d2d_ok = SharedGraphics::new().is_ok();
    let monitors = enumerate_monitors();
    let stats = query_runtime_stats_json(0, 0, &[]);
    let mut report = crate::core::json::JsonValue::object();
    report.insert("ok", crate::core::json::JsonValue::Bool(d2d_ok));
    report.insert(
        "version",
        crate::core::json::JsonValue::String(APP_VERSION.to_string()),
    );
    report.insert("d2dInitialized", crate::core::json::JsonValue::Bool(d2d_ok));
    report.insert(
        "monitorCount",
        crate::core::json::JsonValue::from_usize(monitors.len()),
    );
    report.insert("stats", stats);
    let compact = report.to_string_compact();
    if let Some(p) = out_path {
        let _ = write_text_file_atomic(p, &report.to_string_pretty());
    }
    // GUI 子系统在无控制台/管道关闭时安全忽略写入错误，绝不 panic
    let _ = std::io::Write::write_all(&mut std::io::stdout(), compact.as_bytes());
    let _ = std::io::Write::write_all(&mut std::io::stdout(), b"\n");
    if d2d_ok { 0 } else { 1 }
}

fn run_managed(config_path: PathBuf, parent_pid: Option<u32>, isolated: bool) -> i32 {
    let cfg = match WindowKitConfig::load_from_file(&config_path) {
        Ok(c) => c,
        Err(_) => WindowKitConfig::default(),
    };

    let log_dir = resolve_log_dir(&cfg, &config_path);
    configure_logger(Some(&log_dir), LogLevel::from_str_config(&cfg.log_level));
    let trace_id = next_trace_id("boot");

    if !cfg.should_stay_resident() {
        wk_info!(
            &trace_id,
            "runtime",
            "WindowKit disabled or 0 features enabled, exiting cleanly with 0 hooks"
        );
        flush_logger();
        return 0;
    }

    // 单实例互斥保护：常规模式严守唯一常驻实例；--isolated 隔离验证模式独立互斥避免干扰本机已装正式版
    let mutex_handle = if isolated {
        Err(windows::core::Error::empty())
    } else {
        let mutex_name = to_wide("Local\\Tools3000_WindowKit_SingleInstance");
        unsafe { CreateMutexW(None, false, PCWSTR(mutex_name.as_ptr())) }
    };
    if let Ok(mh) = mutex_handle {
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            let cls = to_wide(CONTROL_WINDOW_CLASS);
            if let Ok(existing) = unsafe { FindWindowW(PCWSTR(cls.as_ptr()), PCWSTR::null()) } {
                if !existing.0.is_null() {
                    unsafe {
                        let _ = PostMessageW(Some(existing), WM_WK_RELOAD_CONFIG, WPARAM(0), LPARAM(0));
                    }
                }
            }
            unsafe {
                let _ = CloseHandle(mh);
            }
            wk_info!(
                &trace_id,
                "runtime",
                "existing WindowKit instance signaled to reload config"
            );
            flush_logger();
            return 0;
        }
    }

    // 创建隐藏顶层控制窗口（注意：严禁使用 HWND_MESSAGE，必须为隐藏顶层以便宿主 FindWindowW 定位）
    let control_hwnd = match create_control_window() {
        Some(h) => h,
        None => {
            wk_error!(&trace_id, "runtime", "failed to create hidden control window");
            flush_logger();
            return 1;
        }
    };

    HOOK_CONTROL_HWND.store(control_hwnd.0 as isize, Ordering::Release);
    crate::ui_slint::set_control_hwnd(control_hwnd);
    let taskbar_msg_name = to_wide("TaskbarCreated");
    let taskbar_msg = unsafe { RegisterWindowMessageW(PCWSTR(taskbar_msg_name.as_ptr())) };
    WM_TASKBAR_CREATED.store(taskbar_msg, Ordering::Release);

    let parent_handle = parent_pid.and_then(|pid| {
        if pid == 0 {
            None
        } else {
            unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid).ok() }
        }
    });
    let coherence_bound = crate::core::input_coherence::init_for_parent_pid(parent_pid);

    let mut runtime = ManagedRuntime::new(control_hwnd, config_path, parent_handle, cfg);
    runtime.quick_switch.set_control_hwnd(control_hwnd);
    runtime.quick_switch.seed_initial_mru();
    runtime.layout_hub.set_control_hwnd(control_hwnd);
    runtime.layout_editor.set_control_hwnd(control_hwnd);
    runtime.workspace_capture.set_control_hwnd(control_hwnd);
    runtime.multi_monitor.set_control_hwnd(control_hwnd);
    runtime.wts_session_registered =
        unsafe { WTSRegisterSessionNotification(control_hwnd, NOTIFY_FOR_THIS_SESSION).is_ok() };
    runtime.reconcile_hooks(&trace_id);
    runtime.schedule_cold_path_trim();

    RUNTIME.with(|cell| {
        *cell.borrow_mut() = Some(runtime);
    });

    unsafe {
        let _ = SetTimer(
            Some(control_hwnd),
            TIMER_PARENT_WATCH,
            PARENT_WATCH_INTERVAL_MS,
            None,
        );
    }

    // 零轮询虚拟桌面变更注册表异步监听器（直接产出内核 Event HANDLE 挂入主线程等待，0 额外线程 / 0 CPU）
    let vd_watcher = VirtualDesktopRegWatcher::try_new();
    wk_info!(
        &trace_id,
        "runtime",
        "Tools3000 WindowKit v{} started (ctrl=0x{:x}, parentPid={:?}, coherence={}, vdWatcher={})",
        APP_VERSION,
        control_hwnd.0 as isize,
        parent_pid,
        coherence_bound,
        vd_watcher.is_some()
    );

    // 主消息循环：MsgWaitForMultipleObjectsEx 同时等待 Win32 消息与虚拟桌面注册表内核事件
    let mut msg = MSG::default();
    let mut quit_received = false;
    unsafe {
        while !quit_received {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    quit_received = true;
                    break;
                }
                let _ = TranslateMessage(&msg);
                let _ = DispatchMessageW(&msg);
            }
            if quit_received {
                break;
            }
            let wait_res = if let Some(ref w) = vd_watcher {
                let handles = [w.event_handle()];
                MsgWaitForMultipleObjectsEx(
                    Some(&handles),
                    INFINITE,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                )
            } else {
                MsgWaitForMultipleObjectsEx(None, INFINITE, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
            };
            if vd_watcher.is_some() && wait_res == WAIT_OBJECT_0 {
                if let Some(ref w) = vd_watcher {
                    w.rearm();
                }
                let _ = SetTimer(
                    Some(control_hwnd),
                    TIMER_DISPLAY_CHANGE_DEBOUNCE,
                    DISPLAY_CHANGE_DEBOUNCE_MS,
                    None,
                );
            }
        }
    }

    // 最终兜底清理（防遗漏）
    RUNTIME.with(|cell| {
        if let Some(mut rt) = cell.borrow_mut().take() {
            rt.graceful_shutdown("final");
        }
    });
    emergency_restore_all_tray_windows();
    flush_logger();

    if let Ok(mh) = mutex_handle {
        unsafe {
            let _ = CloseHandle(mh);
        }
    }
    0
}

fn create_control_window() -> Option<HWND> {
    unsafe {
        let hinst = HINSTANCE(GetModuleHandleW(None).unwrap_or_default().0);
        let cls = to_wide(CONTROL_WINDOW_CLASS);
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(control_wnd_proc),
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: PCWSTR(cls.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);

        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            PCWSTR(cls.as_ptr()),
            PCWSTR::null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinst),
            None,
        )
        .ok()
    }
}

fn main() {
    let _ = apply_child_process_shutdown_priority();
    install_crash_recovery_guards();
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let com_inited = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };

    let exit_code = match parse_cli_args() {
        Ok(CliMode::DumpMonitors { out_path }) => {
            let monitors = enumerate_monitors();
            let json = monitors_to_json(&monitors);
            match write_text_file_atomic(&out_path, &json.to_string_pretty()) {
                Ok(()) => 0,
                Err(_) => 1,
            }
        }
        Ok(CliMode::CaptureWorkspace {
            out_path,
            config_path,
        }) => {
            let cfg = load_config_for_one_shot_capture(config_path.as_deref(), &out_path);
            let json = capture_workspace_v2_json(&cfg, None);
            match write_text_file_atomic(&out_path, &json.to_string_pretty()) {
                Ok(()) => 0,
                Err(_) => 1,
            }
        }
        Ok(CliMode::ImportPowerToys {
            out_path,
            source_path,
        }) => match run_import_powertoys(&out_path, source_path.as_deref()) {
            Ok(()) => 0,
            Err(_) => 1,
        },
        Ok(CliMode::SelfTest { out_path }) => run_self_test(out_path.as_deref()),
        Ok(CliMode::Managed {
            config_path,
            parent_pid,
            isolated,
        }) => run_managed(config_path, parent_pid, isolated),
        Err(_) => 2,
    };

    if com_inited {
        unsafe {
            CoUninitialize();
        }
    }
    std::process::exit(exit_code);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phys_mods_tracks_keys_ignores_injected_and_bridges_async_race() {
        let mut mods = 0u32;
        let mut t_lctrl = 0u32;
        let mut s_lctrl = 0u32;

        // 1. 物理 LAlt 按下：即使 GetAsyncKeyState 竞态滞后返回 false，alt_down 仍为 true
        (mods, t_lctrl, s_lctrl) = update_phys_mods_state(
            mods,
            t_lctrl,
            s_lctrl,
            VK_LMENU.0,
            0x38,
            0,
            1000,
            true,
            false,
        );
        assert_ne!(mods & PHYS_MOD_LALT, 0);
        let eff = resolve_effective_mods(mods, 0, WM_KEYDOWN, false, false, false, false, false);
        assert!(eff.alt);
        assert!(!eff.ctrl);

        // 2. 注入的 LCtrl 按下 (LLKHF_INJECTED) 必须被忽略，不能污染物理位图
        let (mods_inj, _, _) = update_phys_mods_state(
            mods,
            t_lctrl,
            s_lctrl,
            VK_LCONTROL.0,
            0x1D,
            LLKHF_INJECTED.0,
            1005,
            true,
            false,
        );
        assert_eq!(mods_inj, mods);

        // 3. 物理 LShift + LWin 按下与抬起精准对称
        (mods, t_lctrl, s_lctrl) = update_phys_mods_state(
            mods,
            t_lctrl,
            s_lctrl,
            VK_LSHIFT.0,
            0x2A,
            0,
            1010,
            true,
            false,
        );
        (mods, t_lctrl, s_lctrl) = update_phys_mods_state(
            mods,
            t_lctrl,
            s_lctrl,
            VK_LWIN.0,
            0x5B,
            LLKHF_EXTENDED.0,
            1012,
            true,
            false,
        );
        let eff2 = resolve_effective_mods(mods, 0, WM_KEYDOWN, false, false, false, false, false);
        assert!(eff2.alt && eff2.shift && eff2.win && !eff2.ctrl);

        (mods, t_lctrl, s_lctrl) = update_phys_mods_state(
            mods,
            t_lctrl,
            s_lctrl,
            VK_LMENU.0,
            0x38,
            0,
            1050,
            false,
            true,
        );
        (mods, t_lctrl, s_lctrl) = update_phys_mods_state(
            mods,
            t_lctrl,
            s_lctrl,
            VK_LSHIFT.0,
            0x2A,
            0,
            1051,
            false,
            true,
        );
        (mods, _, _) = update_phys_mods_state(
            mods,
            t_lctrl,
            s_lctrl,
            VK_LWIN.0,
            0x5B,
            LLKHF_EXTENDED.0,
            1052,
            false,
            true,
        );
        assert_eq!(mods, 0);
    }

    #[test]
    fn altgr_companion_lctrl_does_not_falsely_set_ctrl_while_real_ctrl_alt_does() {
        // 场景 A：国际布局按 AltGr -> 系统先发同时间戳假 LCtrl (0x21D 或 delta <= 2ms)，再发扩展 RMENU
        let (mods, t_lc, s_lc) = update_phys_mods_state(
            0,
            0,
            0,
            VK_LCONTROL.0,
            ALTGR_FAKE_LCTRL_SCAN,
            0,
            5000,
            true,
            false,
        );
        let (mods, t_lc, s_lc) = update_phys_mods_state(
            mods,
            t_lc,
            s_lc,
            VK_RMENU.0,
            0x38,
            LLKHF_EXTENDED.0,
            5000,
            true,
            false,
        );
        // 即使 GetAsyncKeyState(VK_LCONTROL) 返回 true，AltGr 伴生假 LCtrl 也不应被判为 ctrl_down
        let eff_altgr = resolve_effective_mods(
            mods,
            LLKHF_ALTDOWN.0,
            WM_SYSKEYDOWN,
            true,
            true,
            false,
            false,
            false,
        );
        assert!(eff_altgr.alt);
        assert!(!eff_altgr.ctrl);

        // 松开 RMENU 后自动清理 AltGr 伴生位与假 LCtrl
        let (mods_after, _, _) = update_phys_mods_state(
            mods,
            t_lc,
            s_lc,
            VK_RMENU.0,
            0x38,
            LLKHF_EXTENDED.0,
            5100,
            false,
            true,
        );
        assert_eq!(mods_after, 0);

        // 场景 B：真实按住 LCtrl (普通扫描码 0x1D) 500ms 后再按 RMENU -> 合法 Ctrl+Alt，不误拦原生 Ctrl+Alt+Tab
        let (mods_real, t_lc2, s_lc2) =
            update_phys_mods_state(0, 0, 0, VK_LCONTROL.0, 0x1D, 0, 6000, true, false);
        let (mods_real, _, _) = update_phys_mods_state(
            mods_real,
            t_lc2,
            s_lc2,
            VK_RMENU.0,
            0x38,
            LLKHF_EXTENDED.0,
            6500,
            true,
            false,
        );
        let eff_real = resolve_effective_mods(
            mods_real,
            LLKHF_ALTDOWN.0,
            WM_SYSKEYDOWN,
            true,
            true,
            false,
            false,
            false,
        );
        assert!(eff_real.alt);
        assert!(eff_real.ctrl);
    }

    #[test]
    fn held_alt_repeated_tab_and_stale_ctrl_heal_never_leak_to_windows_alt_tab() {
        // 1. 按住物理 LAlt -> 首记 Tab（即使主线程尚未置 QUICK_SWITCH_IS_OPEN）必须命中 AltTabStep
        let (mut mods, mut t_lc, mut s_lc) =
            update_phys_mods_state(0, 0, 0, VK_LMENU.0, 0x38, 0, 1000, true, false);
        let eff1 =
            resolve_effective_mods(mods, LLKHF_ALTDOWN.0, WM_SYSKEYDOWN, true, false, false, false, false);
        let d1 = decide_quick_switch_hook_action(
            VK_TAB.0, true, false, eff1, true, true, false, false, false, false,
        );
        assert_eq!(
            d1,
            HookQsDecision::AltTabStep {
                reverse: false,
                same_app: false,
            }
        );

        // 2. 注入假 Alt UP（如 winit::force_window_active 的 SendInput）不得污染物理位图；
        //    即使主线程仍在开窗 (qs_open=false, session_active=true) 且系统不再带 LLKHF_ALTDOWN，
        //    继续按住 Alt 连按第 2 次 Tab / Shift+Tab 也必须 100% 吞噬并切项，绝不漏回 Windows 原生切屏！
        (mods, t_lc, s_lc) = update_phys_mods_state(
            mods,
            t_lc,
            s_lc,
            VK_LMENU.0,
            0x38,
            LLKHF_INJECTED.0,
            1010,
            false,
            true,
        );
        assert_ne!(mods & PHYS_MOD_LALT, 0);

        let eff2 =
            resolve_effective_mods(mods, 0, WM_KEYDOWN, false, false, false, false, false);
        assert!(eff2.alt);
        let d2 = decide_quick_switch_hook_action(
            VK_TAB.0, true, false, eff2, true, true, false, false, true, false,
        );
        assert_eq!(
            d2,
            HookQsDecision::AltTabStep {
                reverse: false,
                same_app: false,
            }
        );
        let d2_up = decide_quick_switch_hook_action(
            VK_TAB.0, false, true, eff2, true, true, false, false, true, false,
        );
        assert_eq!(d2_up, HookQsDecision::SwallowOnly);

        // Shift+Tab 反向切项
        let eff2_rev =
            resolve_effective_mods(mods, LLKHF_ALTDOWN.0, WM_SYSKEYDOWN, true, false, false, true, false);
        let d2_rev = decide_quick_switch_hook_action(
            VK_TAB.0, true, false, eff2_rev, true, true, false, true, true, false,
        );
        assert_eq!(
            d2_rev,
            HookQsDecision::AltTabStep {
                reverse: true,
                same_app: false,
            }
        );

        // 3. 远控/UAC 丢失 LCtrl KEYUP 导致 PHYS_MOD_LCTRL 陈旧卡死 > 60ms 时，自愈清零避免放行原生 Alt+Tab；
        //    而刚按下 <= 60ms 的真实 Ctrl 不得被误清（防止 GetAsyncKeyState 瞬态滞后误判）。
        let (stale_mods, t_lc_stale, _) =
            update_phys_mods_state(mods, t_lc, s_lc, VK_LCONTROL.0, 0x1D, 0, 2000, true, false);
        let fresh_kept = heal_stale_phys_mods(
            stale_mods, 2030, 1000, 0, t_lc_stale, 0, 0, 0, true, false, false, false, false, false,
            true,
        );
        assert_ne!(fresh_kept & PHYS_MOD_LCTRL, 0);

        let healed = heal_stale_phys_mods(
            stale_mods, 2100, 1000, 0, t_lc_stale, 0, 0, 0, true, false, false, false, false, false,
            true,
        );
        assert_eq!(healed & PHYS_MOD_LCTRL, 0);
        assert_ne!(healed & PHYS_MOD_LALT, 0);

        // 3b. 跨 UAC/AltGr 丢失 RAlt KEYUP 导致 PHYS_MOD_RALT 陈旧卡死 > 60ms 时，
        //     在非 Alt 会话态下自动自愈清零，确保后续按 LAlt+Tab 松开 LAlt 时不再因陈旧 RAlt 位阻止自动提交；
        //     而活跃 Alt+Tab 会话期内（qs_alt_session_active=true）保护正在按住的 LAlt 不受外部假 Alt UP 误清。
        let stale_ralt_mods = PHYS_MOD_RALT | PHYS_MOD_ALTGR_LCTRL;
        let healed_ralt = heal_stale_phys_mods(
            stale_ralt_mods,
            3100,
            0,
            3000,
            0,
            0,
            0,
            0,
            false,
            false,
            false,
            false,
            false,
            false,
            false,
        );
        assert_eq!(healed_ralt & (PHYS_MOD_RALT | PHYS_MOD_ALTGR_LCTRL), 0);

        let active_lalt_protected = heal_stale_phys_mods(
            PHYS_MOD_LALT,
            3100,
            3000,
            0,
            0,
            0,
            0,
            0,
            false,
            false,
            false,
            false,
            false,
            false,
            true,
        );
        assert_ne!(active_lalt_protected & PHYS_MOD_LALT, 0);

        let eff_healed =
            resolve_effective_mods(healed, LLKHF_ALTDOWN.0, WM_SYSKEYDOWN, true, false, false, false, false);
        assert!(eff_healed.alt && !eff_healed.ctrl);
        let d3 = decide_quick_switch_hook_action(
            VK_TAB.0, true, false, eff_healed, true, true, false, false, false, false,
        );
        assert_eq!(
            d3,
            HookQsDecision::AltTabStep {
                reverse: false,
                same_app: false,
            }
        );

        // 3c. QuickSwitch 打开且按住 Alt 时敲 Space 必须直通 QuickSwitchKey（单手空格切窗），绝不漏给系统搜索
        let d_alt_space = decide_quick_switch_hook_action(
            VK_SPACE.0, true, false, eff_healed, true, true, false, true, true, false,
        );
        assert_eq!(
            d_alt_space,
            HookQsDecision::QuickSwitchKey {
                vk: VK_SPACE.0,
                mod_mask: 1,
            }
        );

        // 3d. 同应用切窗 Alt+` (VK_OEM_3): 非 JIS 冲突布局正常触发；日语 IME / JIS Alt+半角/全角冲突时必须安全放行
        let d_same_app_ok = decide_quick_switch_hook_action(
            VK_OEM_3.0, true, false, eff_healed, true, true, false, false, false, false,
        );
        assert_eq!(
            d_same_app_ok,
            HookQsDecision::AltTabStep {
                reverse: false,
                same_app: true,
            }
        );
        let d_same_app_jis_yield = decide_quick_switch_hook_action(
            VK_OEM_3.0, true, false, eff_healed, true, true, true, false, false, false,
        );
        assert_eq!(d_same_app_jis_yield, HookQsDecision::PassThrough);

        // 4. 真实 Ctrl+Alt+Tab 与 Win+Tab 仍原样放行给系统
        let eff_ctrl_alt = EffectiveMods {
            alt: true,
            ctrl: true,
            shift: false,
            win: false,
        };
        assert_eq!(
            decide_quick_switch_hook_action(
                VK_TAB.0, true, false, eff_ctrl_alt, true, true, false, true, true, false
            ),
            HookQsDecision::PassThrough
        );
        let eff_win_tab = EffectiveMods {
            alt: false,
            ctrl: false,
            shift: false,
            win: true,
        };
        assert_eq!(
            decide_quick_switch_hook_action(
                VK_TAB.0, true, false, eff_win_tab, true, true, false, true, true, false
            ),
            HookQsDecision::PassThrough
        );
    }

    #[test]
    fn test_altgr_15ms_window_and_injected_alt_release_commit_policy() {
        // 1. AltGr 伴生假 LCtrl 与随后扩展 RAlt 延迟 10ms（<= 15ms）：仍识别为 AltGr，不误判 Ctrl+Alt 放行原生切屏
        let (m1, t_lc, s_lc) =
            update_phys_mods_state(0, 0, 0, VK_LCONTROL.0, 0x1D, 0, 5000, true, false);
        let (m2, _, _) = update_phys_mods_state(
            m1,
            t_lc,
            s_lc,
            VK_RMENU.0,
            0x38,
            LLKHF_EXTENDED.0,
            5010,
            true,
            false,
        );
        assert_ne!(m2 & PHYS_MOD_ALTGR_LCTRL, 0);
        let eff = resolve_effective_mods(
            m2,
            LLKHF_ALTDOWN.0,
            WM_SYSKEYDOWN,
            true,
            true,
            false,
            false,
            false,
        );
        assert!(eff.alt && !eff.ctrl);

        // 2. 我方自身前台破锁掩码脉冲（SYNTHETIC_FG_UNLOCK_EXTRA_TAG）绝不触发 Alt 释放提交
        let (commit_self, _) = should_trigger_alt_release_commit(
            VK_MENU.0,
            true,
            true,
            SYNTHETIC_FG_UNLOCK_EXTRA_TAG,
            0,
            false,
            false,
            true,
            true,
        );
        assert!(!commit_self);

        // 3. 第三方改键工具 / 外设宏在速切活跃期内发送的合法注入 Alt UP 必须正常提交切窗（不再松手卡开）
        let (commit_macro, _) = should_trigger_alt_release_commit(
            VK_LMENU.0,
            true,
            true,
            0,
            0,
            false,
            false,
            true,
            true,
        );
        assert!(commit_macro);

        // 4. 若物理 Alt 仍处于按住态，第三方注入 Alt UP 不得提前抢跑提交
        let (commit_while_phys_held, _) = should_trigger_alt_release_commit(
            VK_LMENU.0,
            true,
            true,
            0,
            PHYS_MOD_LALT,
            true,
            false,
            true,
            true,
        );
        assert!(!commit_while_phys_held);

        // 5. 真实物理 Alt UP 正确清除残留位并触发提交
        let (commit_phys, next_mods) = should_trigger_alt_release_commit(
            VK_LMENU.0,
            true,
            false,
            0,
            PHYS_MOD_RALT | PHYS_MOD_ALTGR_LCTRL,
            false,
            false,
            false,
            true,
        );
        assert!(commit_phys);
        assert_eq!(next_mods & (PHYS_MOD_LALT | PHYS_MOD_RALT | PHYS_MOD_ALTGR_LCTRL), 0);
    }

    #[test]
    fn hook_diag_ring_packs_and_formats_key_decisions() {
        record_hook_diag(
            VK_TAB.0,
            WM_SYSKEYDOWN,
            LLKHF_ALTDOWN.0,
            PHYS_MOD_LALT,
            true,
            false,
            false,
            false,
            false,
            false,
            false,
            true,
            true,
            true,
            2,
            12345,
        );
        let summary = format_recent_hook_diag(4);
        assert!(summary.contains("vk=0x09/SKD"), "unexpected diag: {summary}");
        assert!(summary.contains("-> STEP"), "unexpected diag: {summary}");
    }

    #[test]
    fn alt_menu_suppress_mask_guard_skips_shell_staging_and_active_sessions() {
        assert!(should_send_alt_menu_suppress_mask(false, true, "Notepad"));
        assert!(should_send_alt_menu_suppress_mask(false, true, "Chrome_WidgetWin_1"));
        assert!(!should_send_alt_menu_suppress_mask(true, true, "Notepad"));
        assert!(!should_send_alt_menu_suppress_mask(false, false, "Notepad"));
        assert!(!should_send_alt_menu_suppress_mask(false, true, "ForegroundStaging"));
        assert!(!should_send_alt_menu_suppress_mask(false, true, "MultitaskingViewFrame"));
        assert!(!should_send_alt_menu_suppress_mask(false, true, "XamlExplorerHostIslandWindow"));
    }

    #[test]
    fn issue86_own_synthetic_unlock_fastpath_and_alt_up_fallback_mask_matrix() {
        // 1. 仅识别带 LLKHF_INJECTED + SYNTHETIC_FG_UNLOCK_EXTRA_TAG 的我方合成脉冲，绝不误伤物理键与第三方合法改键器
        assert!(is_own_synthetic_unlock_event(true, SYNTHETIC_FG_UNLOCK_EXTRA_TAG));
        assert!(!is_own_synthetic_unlock_event(false, SYNTHETIC_FG_UNLOCK_EXTRA_TAG));
        assert!(!is_own_synthetic_unlock_event(true, 0));
        assert!(!is_own_synthetic_unlock_event(true, 0x1234_5678));

        // 2. 物理 Alt UP 放行前兜底掩码裁决矩阵：
        //    - 吞噬 Tab 时已发过掩码 -> 绝不重复发
        assert!(!should_send_alt_up_fallback_mask(true, false, true));
        assert!(!should_send_alt_up_fallback_mask(true, true, false));
        //    - 鼠标钩子消费了 Alt+Drag / Alt+滚轮且未发过掩码 -> 必补发（防 Win11 记事本松手弹 KeyTips）
        assert!(should_send_alt_up_fallback_mask(false, true, false));
        //    - 极端场景触发了 Alt+Tab 提交但尚未发过掩码 -> 必补发
        assert!(should_send_alt_up_fallback_mask(false, false, true));
        //    - 用户正常单敲 Alt 唤出应用菜单（三者均 false）-> 绝不拦截，保留原生菜单能力
        assert!(!should_send_alt_up_fallback_mask(false, false, false));
    }

    #[test]
    fn issue137_fullscreen_muted_sticky_native_alt_tab_never_mid_hijacks_and_resets_on_alt_up() {
        use std::cell::Cell;

        let mut phys_mods = 0u32;
        let mut t_lc = 0u32;
        let mut s_lc = 0u32;
        let mut native_session = NativeAltTabSessionState::default();

        // 1. Alt 按下前全屏静音 (fullscreen_muted=true) 已生效 -> 按下 LAlt 放行
        let prev = phys_mods;
        (phys_mods, t_lc, s_lc) =
            update_phys_mods_state(phys_mods, t_lc, s_lc, VK_LMENU.0, 0x38, 0, 1000, true, false);
        native_session = reconcile_native_alt_tab_session_before_dispatch(
            native_session,
            VK_LMENU.0,
            true,
            false,
            prev,
            phys_mods,
            LLKHF_ALTDOWN.0,
            true,
            false,
            true,
            1000,
        );
        let eff_alt_down = resolve_effective_mods(
            phys_mods,
            LLKHF_ALTDOWN.0,
            WM_SYSKEYDOWN,
            true,
            false,
            false,
            false,
            false,
        );
        let step_alt = evaluate_quick_switch_hook_step(
            VK_LMENU.0,
            true,
            false,
            eff_alt_down,
            true,
            true,
            true,
            false,
            false,
            false,
            false,
            native_session,
            1000,
            || false,
        );
        assert_eq!(step_alt.decision, HookQsDecision::PassThrough);
        assert!(!step_alt.native_session.active);
        native_session = step_alt.native_session;

        // 2. 全屏静音下按第 1 次 Alt+Tab -> 放行给 Windows 原生切换器，并立即锁定 native_session
        let step_tab1 = evaluate_quick_switch_hook_step(
            VK_TAB.0,
            true,
            false,
            eff_alt_down,
            true,
            true,
            true,
            false,
            false,
            false,
            false,
            native_session,
            1020,
            || false,
        );
        assert_eq!(step_tab1.decision, HookQsDecision::PassThrough);
        assert!(step_tab1.yielded_to_native_switcher);
        assert!(step_tab1.native_session.active);
        assert_eq!(step_tab1.native_session.last_active_time_ms, 1020);
        native_session = step_tab1.native_session;

        // 3. 系统原生切换器弹出夺焦 -> 宿主异步把 fullscreen_muted 切回 false；
        //    按住 Alt 敲第 2 次 Tab：即便前景守卫返回 false，第一道黏滞硬锁仍 100% 无条件放行且 0 次触发前台查询！
        let probe_calls = Cell::new(0u32);
        let step_tab2 = evaluate_quick_switch_hook_step(
            VK_TAB.0,
            true,
            false,
            eff_alt_down,
            false,
            true,
            true,
            false,
            false,
            false,
            false,
            native_session,
            1100,
            || {
                probe_calls.set(probe_calls.get() + 1);
                false
            },
        );
        assert_eq!(step_tab2.decision, HookQsDecision::PassThrough);
        assert!(step_tab2.yielded_to_native_switcher);
        assert!(step_tab2.native_session.active);
        assert_eq!(probe_calls.get(), 0);
        native_session = step_tab2.native_session;

        // 4. 持续按住 Alt 超过 500ms 产生键盘自动重复 WM_SYSKEYDOWN(LAlt) -> 绝不得误清锁定态
        let prev_rep = phys_mods;
        (phys_mods, t_lc, s_lc) =
            update_phys_mods_state(phys_mods, t_lc, s_lc, VK_LMENU.0, 0x38, 0, 1650, true, false);
        native_session = reconcile_native_alt_tab_session_before_dispatch(
            native_session,
            VK_LMENU.0,
            true,
            false,
            prev_rep,
            phys_mods,
            LLKHF_ALTDOWN.0,
            true,
            false,
            true,
            1650,
        );
        assert!(native_session.active);

        // 5. 第 3 次按 Shift+Tab 反向切窗与误触 Alt+` -> 全程继续无条件放行给原生切换器
        let eff_shift_alt = resolve_effective_mods(
            phys_mods | PHYS_MOD_LSHIFT,
            LLKHF_ALTDOWN.0,
            WM_SYSKEYDOWN,
            true,
            false,
            false,
            true,
            false,
        );
        let step_tab3 = evaluate_quick_switch_hook_step(
            VK_TAB.0,
            true,
            false,
            eff_shift_alt,
            false,
            true,
            true,
            false,
            false,
            false,
            false,
            native_session,
            1720,
            || false,
        );
        assert_eq!(step_tab3.decision, HookQsDecision::PassThrough);
        assert!(step_tab3.yielded_to_native_switcher);
        assert!(step_tab3.native_session.active);
        native_session = step_tab3.native_session;

        let step_grave = evaluate_quick_switch_hook_step(
            VK_OEM_3.0,
            true,
            false,
            eff_alt_down,
            false,
            true,
            true,
            false,
            false,
            false,
            false,
            native_session,
            1760,
            || false,
        );
        assert_eq!(step_grave.decision, HookQsDecision::PassThrough);
        assert!(step_grave.yielded_to_native_switcher);
        assert!(step_grave.native_session.active);
        native_session = step_grave.native_session;

        // 6. 双侧 Alt 同时按住时，仅松开 LAlt 但 RAlt 仍按住 -> 不得提前复位，再按 Tab 仍保持透传；直到两侧 Alt 彻底松开才复位
        (phys_mods, t_lc, s_lc) = update_phys_mods_state(
            phys_mods,
            t_lc,
            s_lc,
            VK_RMENU.0,
            0x38,
            LLKHF_EXTENDED.0,
            1780,
            true,
            false,
        );
        (phys_mods, t_lc, s_lc) =
            update_phys_mods_state(phys_mods, t_lc, s_lc, VK_LMENU.0, 0x38, 0, 1790, false, true);
        assert!(!should_reset_native_alt_tab_session_on_alt_up(
            VK_LMENU.0, true, false, 0, phys_mods, false, true,
        ));
        let eff_ralt_only = resolve_effective_mods(
            phys_mods,
            LLKHF_ALTDOWN.0,
            WM_SYSKEYDOWN,
            true,
            false,
            false,
            false,
            false,
        );
        let step_tab_ralt_held = evaluate_quick_switch_hook_step(
            VK_TAB.0,
            true,
            false,
            eff_ralt_only,
            false,
            true,
            true,
            false,
            false,
            false,
            false,
            native_session,
            1800,
            || false,
        );
        assert_eq!(step_tab_ralt_held.decision, HookQsDecision::PassThrough);
        assert!(step_tab_ralt_held.native_session.active);
        (phys_mods, t_lc, s_lc) = update_phys_mods_state(
            phys_mods,
            t_lc,
            s_lc,
            VK_RMENU.0,
            0x38,
            LLKHF_EXTENDED.0,
            1820,
            false,
            true,
        );
        assert!(should_reset_native_alt_tab_session_on_alt_up(
            VK_RMENU.0, true, false, 0, phys_mods, false, false,
        ));
        native_session = NativeAltTabSessionState::default();

        // 7. 下一次在非全屏普通桌面按 Alt+Tab -> Tools3000 Quick Switch 正常接管！
        (phys_mods, _, _) =
            update_phys_mods_state(phys_mods, t_lc, s_lc, VK_LMENU.0, 0x38, 0, 2500, true, false);
        let eff_desktop = resolve_effective_mods(
            phys_mods,
            LLKHF_ALTDOWN.0,
            WM_SYSKEYDOWN,
            true,
            false,
            false,
            false,
            false,
        );
        let step_desktop = evaluate_quick_switch_hook_step(
            VK_TAB.0,
            true,
            false,
            eff_desktop,
            false,
            true,
            true,
            false,
            false,
            false,
            false,
            native_session,
            2520,
            || false,
        );
        assert_eq!(
            step_desktop.decision,
            HookQsDecision::AltTabStep {
                reverse: false,
                same_app: false,
            }
        );
        assert!(!step_desktop.native_session.active);
        assert!(!step_desktop.yielded_to_native_switcher);
    }

    #[test]
    fn issue137_native_task_switcher_foreground_guard_blocks_takeover_and_locks_session() {
        use std::cell::Cell;

        let eff_alt = EffectiveMods {
            alt: true,
            ctrl: false,
            shift: false,
            win: false,
        };

        // 1. 非静音态下，只要当前前台命中任意 Windows 原生切换器类名（含 Win11 XamlExplorerHostIslandWindow），
        //    立刻拒绝接管并锁定本次 Alt 会话；后续连按 Tab 直接由第一道硬锁透传（不再重复查前台）
        for (cls, proc_opt) in [
            ("MultitaskingViewFrame", Some("explorer.exe")),
            ("TaskSwitcherWnd", Some("explorer.exe")),
            ("TaskSwitcherOverlayWnd", None),
            ("ForegroundStaging", Some("explorer.exe")),
            ("XamlExplorerHostIslandWindow", Some("explorer.exe")),
        ] {
            let step1 = evaluate_quick_switch_hook_step(
                VK_TAB.0,
                true,
                false,
                eff_alt,
                false,
                true,
                true,
                false,
                false,
                false,
                false,
                NativeAltTabSessionState::default(),
                3000,
                || crate::core::win_utils::is_windows_native_task_switcher_window(cls, proc_opt),
            );
            assert_eq!(
                step1.decision,
                HookQsDecision::PassThrough,
                "class '{cls}' must block Quick Switch takeover"
            );
            assert!(step1.yielded_to_native_switcher);
            assert!(step1.native_session.active);

            let second_probe = Cell::new(0u32);
            let step2 = evaluate_quick_switch_hook_step(
                VK_TAB.0,
                true,
                false,
                eff_alt,
                false,
                true,
                true,
                false,
                false,
                false,
                false,
                step1.native_session,
                3080,
                || {
                    second_probe.set(second_probe.get() + 1);
                    false
                },
            );
            assert_eq!(step2.decision, HookQsDecision::PassThrough);
            assert!(step2.native_session.active);
            assert_eq!(second_probe.get(), 0);
        }

        // 2. 同应用切窗 Alt+` 在前台为原生切换器时同样拒绝接管并锁定会话
        let step_same_app = evaluate_quick_switch_hook_step(
            VK_OEM_3.0,
            true,
            false,
            eff_alt,
            false,
            true,
            true,
            false,
            false,
            false,
            false,
            NativeAltTabSessionState::default(),
            3200,
            || {
                crate::core::win_utils::is_windows_native_task_switcher_window(
                    "XamlExplorerHostIslandWindow",
                    Some("explorer.exe"),
                )
            },
        );
        assert_eq!(step_same_app.decision, HookQsDecision::PassThrough);
        assert!(step_same_app.native_session.active);

        // 3. 普通按键与 QuickSwitch 已激活态下的连按 Tab 绝不触发前台窗口探测（零热路径开销）
        let hot_probe_calls = Cell::new(0u32);
        let eff_plain = EffectiveMods {
            alt: false,
            ctrl: false,
            shift: false,
            win: false,
        };
        let _ = evaluate_quick_switch_hook_step(
            0x41, // 'A'
            true,
            false,
            eff_plain,
            false,
            true,
            true,
            false,
            false,
            false,
            false,
            NativeAltTabSessionState::default(),
            3300,
            || {
                hot_probe_calls.set(hot_probe_calls.get() + 1);
                true
            },
        );
        let step_qs_active = evaluate_quick_switch_hook_step(
            VK_TAB.0,
            true,
            false,
            eff_alt,
            false,
            true,
            true,
            false,
            true,
            true,
            false,
            NativeAltTabSessionState::default(),
            3320,
            || {
                hot_probe_calls.set(hot_probe_calls.get() + 1);
                true
            },
        );
        assert_eq!(
            step_qs_active.decision,
            HookQsDecision::AltTabStep {
                reverse: false,
                same_app: false,
            }
        );
        assert_eq!(hot_probe_calls.get(), 0);
    }

    #[test]
    fn issue137_native_alt_tab_session_self_heals_after_lost_alt_up_and_supports_macro_release() {
        let locked = NativeAltTabSessionState {
            active: true,
            last_active_time_ms: 4000,
        };

        // 1. 宽限窗内（<= NATIVE_ALT_TAB_STALE_HEAL_MS）不误清陈旧态；超过宽限窗且全部 Alt 已抬起则自动自愈复位
        let kept_within_grace = reconcile_native_alt_tab_session_before_dispatch(
            locked,
            0x41,
            true,
            false,
            0,
            0,
            0,
            false,
            false,
            false,
            4000 + NATIVE_ALT_TAB_STALE_HEAL_MS,
        );
        assert!(kept_within_grace.active);

        let healed_stale = reconcile_native_alt_tab_session_before_dispatch(
            locked,
            0x41,
            true,
            false,
            0,
            0,
            0,
            false,
            false,
            false,
            4000 + NATIVE_ALT_TAB_STALE_HEAL_MS + 1,
        );
        assert!(!healed_stale.active);

        // 2. 新一轮物理 Alt 按下边沿（prev_phys_mods 无 Alt 位）立即自愈复位
        let healed_new_alt_edge = reconcile_native_alt_tab_session_before_dispatch(
            locked,
            VK_LMENU.0,
            true,
            false,
            0,
            PHYS_MOD_LALT,
            LLKHF_ALTDOWN.0,
            true,
            false,
            true,
            4050,
        );
        assert!(!healed_new_alt_edge.active);

        // 3. 第三方改键/宏注入的 Alt UP（物理/异步 Alt 均已抬起）正常复位；我方合成解锁脉冲绝不误复位
        assert!(should_reset_native_alt_tab_session_on_alt_up(
            VK_LMENU.0, true, true, 0, 0, false, false,
        ));
        assert!(!should_reset_native_alt_tab_session_on_alt_up(
            VK_LMENU.0,
            true,
            true,
            SYNTHETIC_FG_UNLOCK_EXTRA_TAG,
            0,
            false,
            false,
        ));
        assert!(!should_reset_native_alt_tab_session_on_alt_up(
            VK_LMENU.0,
            true,
            true,
            0,
            PHYS_MOD_LALT,
            true,
            false,
        ));

        // 4. 诊断环形缓冲正确输出 NAT_TAB 决策标记
        record_hook_diag(
            VK_TAB.0,
            WM_SYSKEYDOWN,
            LLKHF_ALTDOWN.0,
            PHYS_MOD_LALT,
            true,
            false,
            false,
            false,
            false,
            false,
            false,
            false,
            false,
            true,
            7,
            45678,
        );
        let diag = format_recent_hook_diag(4);
        assert!(diag.contains("-> NAT_TAB"), "unexpected diag: {diag}");
    }

    #[test]
    fn dynamic_same_app_hotkey_parsing_and_matching_respects_config_and_disable() {
        // 默认 Alt+`
        assert_eq!(parse_same_app_hotkey("Alt+`"), Some((VK_OEM_3.0, SAME_APP_MOD_ALT)));
        // 自定义 Ctrl+Alt+`
        assert_eq!(
            parse_same_app_hotkey("Ctrl+Alt+`"),
            Some((VK_OEM_3.0, SAME_APP_MOD_CTRL | SAME_APP_MOD_ALT))
        );
        // 自定义 Alt+F1 与单功能键 F8
        assert_eq!(parse_same_app_hotkey("Alt+F1"), Some((0x70, SAME_APP_MOD_ALT)));
        assert_eq!(parse_same_app_hotkey("F8"), Some((0x77, 0)));
        // 空串或无修饰普通字母视为禁用，绝不强抢 Alt+`
        assert_eq!(parse_same_app_hotkey(""), None);
        assert_eq!(parse_same_app_hotkey("   "), None);
        assert_eq!(parse_same_app_hotkey("A"), None);

        // 配置为 Ctrl+Alt+` 时：裸 Alt+` 必须完全放行，Ctrl+Alt+` 正向触发，Ctrl+Alt+Shift+` 反向触发
        let (vk, mods_mask) = parse_same_app_hotkey("Ctrl+Alt+`").unwrap();
        let alt_only = EffectiveMods { alt: true, ctrl: false, shift: false, win: false };
        let ctrl_alt = EffectiveMods { alt: true, ctrl: true, shift: false, win: false };
        let ctrl_alt_shift = EffectiveMods { alt: true, ctrl: true, shift: true, win: false };

        assert_eq!(
            decide_quick_switch_hook_action_with_hotkey(
                VK_OEM_3.0, true, false, alt_only, true, true, vk, mods_mask, false, false, false, false
            ),
            HookQsDecision::PassThrough
        );
        assert_eq!(
            decide_quick_switch_hook_action_with_hotkey(
                VK_OEM_3.0, true, false, ctrl_alt, true, true, vk, mods_mask, true, false, false, false
            ),
            HookQsDecision::AltTabStep { reverse: false, same_app: true }
        );
        assert_eq!(
            decide_quick_switch_hook_action_with_hotkey(
                VK_OEM_3.0, true, false, ctrl_alt_shift, true, true, vk, mods_mask, false, false, false, false
            ),
            HookQsDecision::AltTabStep { reverse: true, same_app: true }
        );

        // 空串禁用（same_app_vk == 0）时，即使 same_app_enabled == true 也绝不拦截 Alt+`
        assert_eq!(
            decide_quick_switch_hook_action_with_hotkey(
                VK_OEM_3.0, true, false, alt_only, true, true, 0, 0, false, false, false, false
            ),
            HookQsDecision::PassThrough
        );
    }

    #[test]
    fn active_qs_alt_session_heals_stale_phys_alt_after_250ms_and_f10_syskeydown_never_sets_alt() {
        // 1. 活跃 Alt+Tab 会话期内，双侧物理 Alt 抬起 <= 250ms 仍受保护（免疫外部假 Alt UP 脉冲）
        let within_250 = heal_stale_phys_mods(
            PHYS_MOD_LALT,
            3250,
            3000,
            0,
            0,
            0,
            0,
            0,
            false,
            false,
            false,
            false,
            false,
            false,
            true,
        );
        assert_ne!(within_250 & PHYS_MOD_LALT, 0);
        assert!(!should_force_end_stale_qs_alt_session(
            true,
            PHYS_MOD_LALT,
            within_250,
            false,
            false,
            3250,
            3000,
            0,
            3000,
        ));

        // 2. 活跃 Alt+Tab 会话期内，双侧物理 Alt 均未按下且超过 250ms（如 UAC/锁屏吞掉 Alt UP）-> 强制自愈清零并收尾会话
        let healed_251 = heal_stale_phys_mods(
            PHYS_MOD_LALT | PHYS_MOD_RALT,
            3251,
            3000,
            3000,
            0,
            0,
            0,
            0,
            false,
            false,
            false,
            false,
            false,
            false,
            true,
        );
        assert_eq!(healed_251 & (PHYS_MOD_LALT | PHYS_MOD_RALT), 0);
        assert!(should_force_end_stale_qs_alt_session(
            true,
            PHYS_MOD_LALT | PHYS_MOD_RALT,
            healed_251,
            false,
            false,
            3251,
            3000,
            3000,
            3000,
        ));

        // 3. F10 触发 WM_SYSKEYDOWN / WM_SYSKEYUP 时 LLKHF_ALTDOWN=0，严禁误判 alt=true
        let eff_f10_down = resolve_effective_mods(0, 0, WM_SYSKEYDOWN, false, false, false, false, false);
        assert!(!eff_f10_down.alt, "WM_SYSKEYDOWN without LLKHF_ALTDOWN (e.g. F10) must not set alt=true");
        let eff_f10_up = resolve_effective_mods(0, 0, WM_SYSKEYUP, false, false, false, false, false);
        assert!(!eff_f10_up.alt, "WM_SYSKEYUP without LLKHF_ALTDOWN must not set alt=true");

        // 真正带 LLKHF_ALTDOWN 时正确置 alt=true
        let eff_real_alt = resolve_effective_mods(0, LLKHF_ALTDOWN.0, WM_SYSKEYDOWN, false, false, false, false, false);
        assert!(eff_real_alt.alt);
    }

    #[test]
    fn should_intercept_snap_wheel_enforces_all_safety_guards() {
        // 常规 Shift 拖拽激活浮层 + 开启开关 + >=2 非空布局 -> 向下 +1 / 向上 -1
        assert_eq!(should_intercept_snap_wheel(true, true, true, false, true, -120), Some(1));
        assert_eq!(should_intercept_snap_wheel(true, true, true, false, true, 120), Some(-1));
        assert_eq!(should_intercept_snap_wheel(true, true, true, false, true, 0), None);

        // 浮层未显示 -> 100% 透传零干扰
        assert_eq!(should_intercept_snap_wheel(false, true, true, false, false, -120), None);
        // 开关关闭 -> 100% 透传
        assert_eq!(should_intercept_snap_wheel(true, false, true, false, false, -120), None);
        // 可用非空布局不足 2 个 -> 连拦截都不做，100% 放行原生滚轮
        assert_eq!(should_intercept_snap_wheel(true, true, false, false, false, -120), None);
        // Alt 调透明度冲突 -> 避让透明度调节
        assert_eq!(should_intercept_snap_wheel(true, true, true, true, true, -120), None);
        // Alt 按下但 Alt 调透明度关闭（如 Alt+Drag 吸附）-> 正常允许滚轮切布局
        assert_eq!(should_intercept_snap_wheel(true, true, true, true, false, -120), Some(1));
    }

    #[test]
    fn load_config_for_one_shot_capture_prefers_explicit_and_sibling_runtime_config() {
        let base = std::env::temp_dir().join(format!(
            "t3k_wk_capture_cfg_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();

        let runtime_cfg_path = base.join("window_kit_runtime.json");
        std::fs::write(
            &runtime_cfg_path,
            r#"{"enabled":true,"features":{"snapZones":true},"snapZones":{"activeLayoutId":"template_grid","scrollWheelSwitchLayout":false}}"#,
        )
        .unwrap();
        let explicit_cfg_path = base.join("explicit.json");
        std::fs::write(
            &explicit_cfg_path,
            r#"{"enabled":true,"features":{"snapZones":false},"snapZones":{"activeLayoutId":"template_columns"}}"#,
        )
        .unwrap();
        let out_path = base.join("wk_capture_out.json");

        // 1. 显式 --config 优先级最高
        let c1 = load_config_for_one_shot_capture(Some(&explicit_cfg_path), &out_path);
        assert!(!c1.features.snap_zones);
        assert_eq!(c1.snap_zones.active_layout_id, "template_columns");

        // 2. 未显式传 --config 时自动加载同级 window_kit_runtime.json
        let c2 = load_config_for_one_shot_capture(None, &out_path);
        assert!(c2.features.snap_zones);
        assert_eq!(c2.snap_zones.active_layout_id, "template_grid");
        assert!(!c2.snap_zones.scroll_wheel_switch_layout);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn alt_drag_bypasses_tools3000_interactive_overlays() {
        assert!(is_tools3000_interactive_overlay_class("Tools3000_CaptureOverlay"));
        assert!(is_tools3000_interactive_overlay_class("Tools3000_ScrollCaptureOverlay"));
        assert!(is_tools3000_interactive_overlay_class("Tools3000_PinWindow"));
        assert!(is_tools3000_interactive_overlay_class("Tools3000_PinZoomStage"));
        assert!(is_tools3000_interactive_overlay_class("Tools3000_SpotlightOverlay"));
        assert!(is_tools3000_interactive_overlay_class("Tools3000_ScreenAnnotatorOverlay"));
        assert!(is_tools3000_interactive_overlay_class("Tools3000_CollageEditor"));
        assert!(!is_tools3000_interactive_overlay_class("Notepad"));
        assert!(!is_tools3000_interactive_overlay_class("CabinetWClass"));
    }

    #[test]
    fn opacity_wheel_bypasses_tools3000_pin_and_interactive_overlays() {
        // 普通第三方窗口上 Alt+滚轮：开启时拦截调节透明度
        assert!(should_intercept_opacity_wheel(true, WM_MOUSEWHEEL, true, false));
        // 光标位于 Tools3000 贴图/硬件缩放舞台等交互浮层上方：必须放行，绝不截胡贴图 Alt+滚轮精细缩放 (#393)
        assert!(!should_intercept_opacity_wheel(true, WM_MOUSEWHEEL, true, true));
        // 未按 Alt / 非滚轮消息 / 功能未启用：全部放行
        assert!(!should_intercept_opacity_wheel(false, WM_MOUSEWHEEL, true, false));
        assert!(!should_intercept_opacity_wheel(true, WM_LBUTTONDOWN, true, false));
        assert!(!should_intercept_opacity_wheel(true, WM_MOUSEWHEEL, false, false));
        // 贴图等自有浮层上 Alt+滚轮即使关闭窗口透明度也必须武装 0xE8 菜单抑制掩码 (#393)
        assert!(should_arm_alt_menu_mask_on_overlay_wheel(true, WM_MOUSEWHEEL, true));
        assert!(!should_arm_alt_menu_mask_on_overlay_wheel(true, WM_MOUSEWHEEL, false));
        assert!(!should_arm_alt_menu_mask_on_overlay_wheel(false, WM_MOUSEWHEEL, true));
    }
}
