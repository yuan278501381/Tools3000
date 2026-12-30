//! 剪贴板前台窗口校验、3 级破前景锁激活、防 Alt 菜单劫持 `Ctrl+V` 投递与串行粘贴队列工作线程 (`clipboard_win32_focus.rs`)。
//!
//! 1:1 复刻 `main` (`e3fb5d09`)：
//! - `WinUtilsWindowDwm.cpp::activateWindowForeground` 3 级破前景锁；
//! - `ClipboardManager.cpp`：`normalizeValidTargetHwnd`、`findFallbackTargetWindowBelow`、
//!   `isTargetForegroundActive`、`resolvePostFocusSettleDelayMs`、`buildCtrlVPasteInputs`、
//!   `sendCtrlVPasteAsync`（含 `showEpoch` 与前台防误贴守卫、残留修饰键软释放 + `notifyModifiersSoftReleased`）；
//! - `ClipboardManager.cpp` 单后台串行粘贴队列投递 worker（60ms 消费缓冲、物理按住 Ctrl 连射不补发 KEYUP、`0xFC` 消 Alt）。

use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use t3k_clipboard::PasteQueueItem;
use t3k_hooks::KeyboardHookEngine;
use t3k_hooks::constants::{
    APP_MOD_MASK_ALT, APP_MOD_MASK_CTRL, APP_MOD_MASK_SHIFT, APP_MOD_MASK_WIN, TAG_INTERNAL_KB,
    TAG_INTERNAL_PASTE_QUEUE, VK_NONAME,
};
use t3k_logging::{t3k_info, t3k_warn};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentProcessId, GetCurrentThreadId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, MAP_VIRTUAL_KEY_TYPE, MapVirtualKeyW, SendInput,
    SetActiveWindow, SetFocus, VIRTUAL_KEY, VK_CONTROL, VK_F24, VK_INSERT, VK_LBUTTON,
    VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL, VK_RMENU, VK_RSHIFT,
    VK_RWIN, VK_SHIFT, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, BringWindowToTop, GA_ROOT, GUITHREADINFO, GW_HWNDNEXT,
    GWL_EXSTYLE, GetAncestor, GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetTopWindow,
    GetWindow, GetWindowLongPtrW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId,
    HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST, IsChild, IsIconic, IsWindow, IsWindowVisible,
    LSFW_UNLOCK, LockSetForegroundWindow, MSG, PM_NOREMOVE, PeekMessageW, SW_RESTORE, SW_SHOW,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow, SwitchToThisWindow, WM_USER,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
};

use crate::clipboard_win32::{
    query_exe_name_for_hwnd, write_history_item_to_os_clipboard,
    write_text_and_rich_to_os_clipboard,
};
use crate::runtime_wiring::{P1RuntimeCoordinator, monotonic_ms};

const MAPVK_VK_TO_VSC_CODE: MAP_VIRTUAL_KEY_TYPE = MAP_VIRTUAL_KEY_TYPE(0);
const GUI_CARETBLINKING_FLAG: u32 = 0x0000_0001;

static ACTIVE_CLIPBOARD_POPUP_HWND: AtomicIsize = AtomicIsize::new(0);
static POPUP_SHOW_EPOCH_HINT: AtomicU64 = AtomicU64::new(0);

/// 记录当前活跃剪贴板弹窗 HWND（供前台安全守卫与目标窗口过滤 0 成本读取）。
pub fn set_active_clipboard_popup_hwnd(hwnd_raw: isize) {
    ACTIVE_CLIPBOARD_POPUP_HWND.store(hwnd_raw, Ordering::Release);
}

pub fn active_clipboard_popup_hwnd() -> isize {
    ACTIVE_CLIPBOARD_POPUP_HWND.load(Ordering::Acquire)
}

/// 单调推进剪贴板显示代际提示（发键前若大于启动代际则立即中止防误贴）。
pub fn notify_popup_show_epoch_hint(show_epoch: u64) {
    if show_epoch == 0 {
        return;
    }
    let mut cur = POPUP_SHOW_EPOCH_HINT.load(Ordering::Acquire);
    while show_epoch > cur {
        match POPUP_SHOW_EPOCH_HINT.compare_exchange_weak(
            cur,
            show_epoch,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => break,
            Err(actual) => cur = actual,
        }
    }
}

pub fn current_popup_show_epoch_hint() -> u64 {
    POPUP_SHOW_EPOCH_HINT.load(Ordering::Acquire)
}

fn query_window_class_name(hwnd: HWND) -> String {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return String::new();
    }
    let mut buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..len as usize])
    }
}

pub(crate) fn query_window_class_name_pub(hwnd: HWND) -> String {
    query_window_class_name(hwnd)
}

fn query_window_title(hwnd: HWND) -> String {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return String::new();
    }
    let mut buf = [0u16; 128];
    let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if len <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..len as usize])
    }
}

fn is_taskbar_window(hwnd: HWND) -> bool {
    let cls = query_window_class_name(hwnd);
    cls.eq_ignore_ascii_case("Shell_TrayWnd")
        || cls.eq_ignore_ascii_case("Shell_SecondaryTrayWnd")
        || cls.eq_ignore_ascii_case("NotifyIconOverflowWindow")
        || cls.eq_ignore_ascii_case("TopLevelWindowForOverflowXamlIsland")
}

fn is_desktop_shell_class(cls: &str) -> bool {
    cls.eq_ignore_ascii_case("Progman") || cls.eq_ignore_ascii_case("WorkerW")
}

fn is_inline_edit_control_class(cls: &str) -> bool {
    cls.eq_ignore_ascii_case("Edit")
        || cls.eq_ignore_ascii_case("RichEdit20W")
        || cls.eq_ignore_ascii_case("RichEdit50W")
        || cls.eq_ignore_ascii_case("RICHEDIT50W")
        || cls.eq_ignore_ascii_case("DirectUIHWND")
        || cls.eq_ignore_ascii_case("Windows.UI.Core.CoreWindow")
}

fn is_transient_internal_overlay_class(cls: &str) -> bool {
    cls.starts_with("Tools3000_")
        && !cls.eq_ignore_ascii_case("Tools3000_MainWindow")
        && !cls.eq_ignore_ascii_case("Tools3000_SettingsWindow")
        && !cls.eq_ignore_ascii_case("Tools3000_TodoWindow")
}

/// 判定给定句柄是否属于剪贴板弹窗自身（或其子窗）。
pub fn is_clipboard_popup_hwnd(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    let active_raw = ACTIVE_CLIPBOARD_POPUP_HWND.load(Ordering::Acquire);
    if active_raw != 0 {
        let active = HWND(active_raw as *mut c_void);
        if hwnd == active || unsafe { IsChild(active, hwnd).as_bool() } {
            return true;
        }
        let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
        if !root.0.is_null() && (root == active || unsafe { IsChild(active, root).as_bool() }) {
            return true;
        }
    }
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    let probe = if !root.0.is_null() { root } else { hwnd };
    let cls = query_window_class_name(probe);
    if cls == "Tools3000_ClipboardWindow" {
        return true;
    }
    let title = query_window_title(probe);
    title == "Tools3000_ClipboardUi"
}

fn has_active_desktop_inline_edit(root: HWND) -> bool {
    if root.0.is_null() || !unsafe { IsWindow(Some(root)).as_bool() && IsWindowVisible(root).as_bool() }
    {
        return false;
    }
    let mut root_pid = 0u32;
    let tid = unsafe { GetWindowThreadProcessId(root, Some(&mut root_pid)) };
    if tid == 0 {
        return false;
    }
    let mut gui = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetGUIThreadInfo(tid, &mut gui) }.is_err() {
        return false;
    }
    for cand in [gui.hwndFocus, gui.hwndCaret] {
        if cand.0.is_null()
            || !unsafe { IsWindow(Some(cand)).as_bool() && IsWindowVisible(cand).as_bool() }
        {
            continue;
        }
        let cls = query_window_class_name(cand);
        if !is_inline_edit_control_class(&cls) {
            continue;
        }
        let mut cand_pid = 0u32;
        unsafe {
            let _ = GetWindowThreadProcessId(cand, Some(&mut cand_pid));
        }
        if cand_pid == 0 || cand_pid != root_pid {
            continue;
        }
        let mut rc = RECT::default();
        if unsafe { GetWindowRect(cand, &mut rc) }.is_ok()
            && rc.right > rc.left
            && rc.bottom > rc.top
            && (gui.hwndCaret == cand || (gui.flags.0 & GUI_CARETBLINKING_FLAG) != 0)
        {
            return true;
        }
    }
    false
}

/// 1:1 复刻 `main:ClipboardManager::normalizeValidTargetHwnd`：
/// 过滤空句柄、自身剪贴板窗、不可见窗、任务栏、`WS_EX_NOACTIVATE`、瞬态内部浮层与空闲桌面
/// （但精准放行处于 F2/慢双击内联重命名态的桌面 Edit 控件）。
pub fn normalize_valid_target_hwnd(candidate: HWND, self_hwnd: Option<HWND>) -> Option<HWND> {
    if candidate.0.is_null() || !unsafe { IsWindow(Some(candidate)).as_bool() } {
        return None;
    }
    let mut root = unsafe { GetAncestor(candidate, GA_ROOT) };
    if root.0.is_null() || !unsafe { IsWindow(Some(root)).as_bool() } {
        root = candidate;
    }
    if let Some(sh) = self_hwnd
        && !sh.0.is_null()
        && (root == sh || unsafe { IsChild(sh, root).as_bool() })
    {
        return None;
    }
    if is_clipboard_popup_hwnd(root) {
        return None;
    }
    if !unsafe { IsWindowVisible(root).as_bool() } {
        return None;
    }
    if is_taskbar_window(root) {
        return None;
    }
    let ex_style = unsafe { GetWindowLongPtrW(root, GWL_EXSTYLE) } as u32;
    if (ex_style & WS_EX_NOACTIVATE.0) != 0 {
        return None;
    }
    let cls = query_window_class_name(root);
    if is_desktop_shell_class(&cls) {
        if candidate != root
            && unsafe { IsWindowVisible(candidate).as_bool() }
            && is_inline_edit_control_class(&query_window_class_name(candidate))
        {
            return Some(root);
        }
        if has_active_desktop_inline_edit(root) {
            return Some(root);
        }
        return None;
    }
    if is_transient_internal_overlay_class(&cls) {
        return None;
    }
    Some(root)
}

/// 沿 Z-Order 向下寻找第一个可见、非最小化、合法的外部目标应用窗口。
pub fn find_fallback_target_window_below(self_hwnd: Option<HWND>) -> Option<HWND> {
    let mut cur = match self_hwnd.filter(|h| !h.0.is_null()) {
        Some(h) => unsafe { GetWindow(h, GW_HWNDNEXT) }.ok(),
        None => unsafe { GetTopWindow(None) }.ok(),
    };
    let mut scanned = 0usize;
    while let Some(win) = cur {
        if scanned >= 256 {
            break;
        }
        scanned += 1;
        if unsafe { IsWindowVisible(win).as_bool() && !IsIconic(win).as_bool() } {
            let ex = unsafe { GetWindowLongPtrW(win, GWL_EXSTYLE) } as u32;
            let skip_mask = WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0 | WS_EX_TRANSPARENT.0;
            if (ex & skip_mask) == 0 {
                let cls = query_window_class_name(win);
                if !is_desktop_shell_class(&cls)
                    && let Some(valid) = normalize_valid_target_hwnd(win, self_hwnd)
                {
                    let mut rc = RECT::default();
                    if unsafe { GetWindowRect(valid, &mut rc) }.is_ok()
                        && (rc.right - rc.left) >= 60
                        && (rc.bottom - rc.top) >= 40
                    {
                        return Some(valid);
                    }
                }
            }
        }
        cur = unsafe { GetWindow(win, GW_HWNDNEXT) }.ok();
    }
    None
}

/// 校验目标顶层窗（或其任一子窗）是否已真正位于 Win32 前台。
pub fn is_target_foreground_active(target: HWND) -> bool {
    if target.0.is_null() || !unsafe { IsWindow(Some(target)).as_bool() } {
        return false;
    }
    let fg = unsafe { GetForegroundWindow() };
    if fg.0.is_null() {
        return false;
    }
    if fg == target {
        return true;
    }
    let fg_root = unsafe { GetAncestor(fg, GA_ROOT) };
    if fg_root == target {
        return true;
    }
    let target_root = unsafe { GetAncestor(target, GA_ROOT) };
    !target_root.0.is_null() && (fg == target_root || fg_root == target_root)
}

fn pulse_neutral_foreground_unlock() {
    let inputs = [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_F24,
                    wScan: 0,
                    dwFlags: KEYBD_EVENT_FLAGS(0),
                    time: 0,
                    dwExtraInfo: TAG_INTERNAL_KB,
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_F24,
                    wScan: 0,
                    dwFlags: KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: TAG_INTERNAL_KB,
                },
            },
        },
    ];
    unsafe {
        let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

/// 核查目标窗口是否已取得 Win32 前台且其所属 GUI 线程已持有非空键盘焦点。
pub fn is_window_keyboard_focused(hwnd: HWND) -> bool {
    if !is_target_foreground_active(hwnd) {
        return false;
    }
    let tid = unsafe { GetWindowThreadProcessId(hwnd, None) };
    if tid == 0 {
        return false;
    }
    let mut gti = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetGUIThreadInfo(tid, &mut gti) }.is_err() {
        return true;
    }
    let f = gti.hwndFocus;
    !f.0.is_null() && (f == hwnd || unsafe { IsChild(hwnd, f).as_bool() })
}

/// 确保当前后台工作线程已初始化 Win32 线程消息队列：
/// `AttachThreadInput` 要求双方线程均拥有消息队列，否则会在新派生的 IPC / 导航工作线程上静默失败。
#[inline]
fn ensure_current_thread_message_queue() {
    unsafe {
        let mut msg = MSG::default();
        let _ = PeekMessageW(&mut msg, None, WM_USER, WM_USER, PM_NOREMOVE);
    }
}

/// 在目标窗口已进入前台或已附着输入线程时，同步补全 Win32 活动窗与键盘输入焦点（修复从
/// `WS_EX_NOACTIVATE` 切入打字态时前景已切换但 `hwndFocus` 仍为空致 0 字符写入的问题）。
fn ensure_target_window_keyboard_focus(
    hwnd: HWND,
    target_thread: u32,
    cur_thread: u32,
    already_attached_target: bool,
) {
    if target_thread == 0 {
        return;
    }
    if target_thread == cur_thread || already_attached_target {
        unsafe {
            let _ = SetActiveWindow(hwnd);
            let _ = SetFocus(Some(hwnd));
        }
        return;
    }
    if is_window_keyboard_focused(hwnd) {
        return;
    }
    ensure_current_thread_message_queue();
    let attached = unsafe { AttachThreadInput(cur_thread, target_thread, true).as_bool() };
    if attached {
        unsafe {
            let _ = SetActiveWindow(hwnd);
            let _ = SetFocus(Some(hwnd));
            let _ = AttachThreadInput(cur_thread, target_thread, false);
        }
    }
}

/// 剥离窗口上的 `WS_EX_NOACTIVATE` 扩展样式并强力激活为 Win32 前台键盘输入焦点窗口。
/// 专供剪贴板无焦悬浮窗切入交互搜索/备注/编辑打字态，避免等待跨进程 IPC 时被前景锁或
/// `WS_EX_NOACTIVATE` 阻断 `SetForegroundWindow` 与 `SetFocus`。
pub fn clear_no_activate_style_and_activate_foreground(hwnd: HWND) -> bool {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return false;
    }
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        if (ex as u32 & WS_EX_NOACTIVATE.0) != 0 {
            let next = ex & !(WS_EX_NOACTIVATE.0 as isize);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
    let activated = activate_window_foreground(hwnd);
    if activated || is_target_foreground_active(hwnd) {
        // 仅针对剪贴板自绘单顶层窗口在切入交互打字态时显式补齐 `hwndFocus`；
        // 外部目标应用窗由 `activate_window_foreground` 走纯前景激活，绝不强行 `SetFocus(root)` 抢走子编辑框焦点。
        let cur_thread = unsafe { GetCurrentThreadId() };
        let target_thread = unsafe { GetWindowThreadProcessId(hwnd, None) };
        ensure_target_window_keyboard_focus(hwnd, target_thread, cur_thread, false);
        true
    } else {
        false
    }
}

/// 1:1 复刻 `main:WinUtils::activateWindowForeground` 3 级破前景锁：
/// - 快速路径：`AllowSetForegroundWindow(ASFW_ANY)` + `LockSetForegroundWindow(LSFW_UNLOCK)` + `SetForegroundWindow`；
/// - 1 级破锁：`AttachThreadInput`（挂前台与目标线程）+ `HWND_TOPMOST`/`HWND_NOTOPMOST` 脉冲 + `BringWindowToTop` + `SetForegroundWindow`；
/// - 2 级破锁：注入中性 `VK_F24` 重置 `ForegroundLockTimeout` 后重试；
/// - 3 级破锁：Shell 同款 `SwitchToThisWindow(hwnd, TRUE)` 兼容跨完整性/UIPI 拦截。
///
/// 关键约束：对外部进程顶层窗口**严禁**调用 `SetFocus(Some(hwnd))`，以免把原本在子编辑控件（如 WinForms
/// `TextBox` / `Edit`）上的输入焦点强行抢到外层顶层窗壳子上导致后续 `Ctrl+V` 失效。
pub fn activate_window_foreground(hwnd: HWND) -> bool {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return false;
    }

    let keep_topmost =
        (unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0) != 0;
    let cur_thread = unsafe { GetCurrentThreadId() };
    let target_thread = unsafe { GetWindowThreadProcessId(hwnd, None) };
    let is_fg_owned = || -> bool {
        let fg_now = unsafe { GetForegroundWindow() };
        fg_now == hwnd || (!fg_now.0.is_null() && unsafe { IsChild(hwnd, fg_now).as_bool() })
    };
    let elevate_z_order = || unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
        );
        if !keep_topmost {
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_NOTOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            );
        }
    };

    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        } else if !IsWindowVisible(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let _ = LockSetForegroundWindow(LSFW_UNLOCK);
        if SetForegroundWindow(hwnd).as_bool() && is_fg_owned() {
            let _ = SetWindowPos(
                hwnd,
                Some(if keep_topmost { HWND_TOPMOST } else { HWND_TOP }),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            );
            let _ = BringWindowToTop(hwnd);
            if target_thread == cur_thread {
                let _ = SetActiveWindow(hwnd);
            }
            return true;
        }
    }

    let fg = unsafe { GetForegroundWindow() };
    let fg_thread = if !fg.0.is_null() {
        unsafe { GetWindowThreadProcessId(fg, None) }
    } else {
        0
    };

    ensure_current_thread_message_queue();
    let attached_fg = fg_thread != 0
        && fg_thread != cur_thread
        && unsafe { AttachThreadInput(cur_thread, fg_thread, true).as_bool() };
    let attached_target = target_thread != 0
        && target_thread != cur_thread
        && target_thread != fg_thread
        && unsafe { AttachThreadInput(cur_thread, target_thread, true).as_bool() };

    // 1 级破锁
    elevate_z_order();
    let mut ok = unsafe {
        let _ = BringWindowToTop(hwnd);
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let r = SetForegroundWindow(hwnd).as_bool();
        if target_thread == cur_thread {
            let _ = SetActiveWindow(hwnd);
        }
        r
    };

    // 2 级破锁：VK_F24 解锁 ForegroundLockTimeout
    if !ok || !is_fg_owned() {
        pulse_neutral_foreground_unlock();
        elevate_z_order();
        unsafe {
            let _ = BringWindowToTop(hwnd);
            ok = SetForegroundWindow(hwnd).as_bool();
            if target_thread == cur_thread {
                let _ = SetActiveWindow(hwnd);
            }
        }
    }

    // 3 级破锁：SwitchToThisWindow
    if !ok || !is_fg_owned() {
        unsafe {
            SwitchToThisWindow(hwnd, true);
        }
        elevate_z_order();
        unsafe {
            let _ = BringWindowToTop(hwnd);
            ok = SetForegroundWindow(hwnd).as_bool();
            if target_thread == cur_thread {
                let _ = SetActiveWindow(hwnd);
            }
        }
    }

    unsafe {
        if attached_target {
            let _ = AttachThreadInput(cur_thread, target_thread, false);
        }
        if attached_fg {
            let _ = AttachThreadInput(cur_thread, fg_thread, false);
        }
        if keep_topmost {
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    ok || is_fg_owned()
}

/// 纯函数：按目标进程家族返回焦点落位后的自适应回稳延迟（毫秒）。
/// Chromium/Electron/Firefox/IDE/IM 多进程渲染架构返回 `65ms`，同进程 `35ms`，其余原生 `25ms`。
pub fn resolve_post_focus_settle_delay_ms(target_exe: &str, same_process: bool) -> u64 {
    if same_process {
        return 35;
    }
    let base = target_exe
        .rsplit_once(['\\', '/'])
        .map_or(target_exe, |(_, f)| f)
        .trim();
    if base.is_empty() || base.len() > 64 {
        return 25;
    }
    let lower = base.to_ascii_lowercase();
    match lower.as_str() {
        "chrome.exe"
        | "msedge.exe"
        | "brave.exe"
        | "vivaldi.exe"
        | "opera.exe"
        | "arc.exe"
        | "firefox.exe"
        | "zen.exe"
        | "waterfox.exe"
        | "code.exe"
        | "code - insiders.exe"
        | "cursor.exe"
        | "windsurf.exe"
        | "antigravity.exe"
        | "claude.exe"
        | "chatgpt.exe"
        | "trae.exe"
        | "zed.exe"
        | "doubao.exe"
        | "kimi.exe"
        | "yuanbao.exe"
        | "cherry-studio.exe"
        | "chatbox.exe"
        | "electron.exe"
        | "wechat.exe"
        | "weixin.exe"
        | "qq.exe"
        | "feishu.exe"
        | "lark.exe"
        | "dingtalk.exe"
        | "slack.exe"
        | "discord.exe"
        | "notion.exe"
        | "obsidian.exe" => 65,
        _ => 25,
    }
}

/// 纯函数：无焦悬浮双击/回车快车道保底沉降延迟（毫秒）：
/// 多进程 Web/Electron 宿主（含 `antigravity.exe`、`cursor.exe`、`chrome.exe` 等）保底提升至 `40ms`，
/// 防止刚点击卡片或隐藏窗交接期间 Chromium 渲染进程 DOM 焦点尚未回稳即注入 `Ctrl+V` 导致丢粘贴。
pub fn resolve_focus_free_fast_lane_delay_ms(target_exe: &str, same_process: bool) -> u64 {
    if resolve_post_focus_settle_delay_ms(target_exe, same_process) >= 65 {
        40
    } else {
        15
    }
}

/// 左右侧别与通用修饰键的实时快照：
/// Windows `win32k` 对 `VK_LMENU`/`VK_RMENU`/`VK_LSHIFT`/`VK_RSHIFT` 独立维护按下状态，
/// 若仅发送通用 `VK_MENU`/`VK_SHIFT` `KEYUP`，无法清零通过侧别 VK 按下的状态，会导致随后的 `Ctrl+V`
/// 退化为 `Alt+Ctrl+V` / `Ctrl+Shift+V` 被目标编辑控件（如 WinForms `TextBox`）丢弃。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ModifierKeySnapshot {
    pub lalt: bool,
    pub ralt: bool,
    pub generic_alt: bool,
    pub lshift: bool,
    pub rshift: bool,
    pub generic_shift: bool,
    pub lwin: bool,
    pub rwin: bool,
    pub lctrl: bool,
    pub rctrl: bool,
    pub generic_ctrl: bool,
}

impl ModifierKeySnapshot {
    pub fn sample_live() -> Self {
        Self {
            lalt: is_vk_down_async(VK_LMENU),
            ralt: is_vk_down_async(VK_RMENU),
            generic_alt: is_vk_down_async(VK_MENU),
            lshift: is_vk_down_async(VK_LSHIFT),
            rshift: is_vk_down_async(VK_RSHIFT),
            generic_shift: is_vk_down_async(VK_SHIFT),
            lwin: is_vk_down_async(VK_LWIN),
            rwin: is_vk_down_async(VK_RWIN),
            lctrl: is_vk_down_async(VK_LCONTROL),
            rctrl: is_vk_down_async(VK_RCONTROL),
            generic_ctrl: is_vk_down_async(VK_CONTROL),
        }
    }

    #[inline]
    pub const fn any_alt(self) -> bool {
        self.lalt || self.ralt || self.generic_alt
    }

    #[inline]
    pub const fn any_shift(self) -> bool {
        self.lshift || self.rshift || self.generic_shift
    }

    #[inline]
    pub const fn any_win(self) -> bool {
        self.lwin || self.rwin
    }

    #[inline]
    pub const fn any_ctrl(self) -> bool {
        self.lctrl || self.rctrl || self.generic_ctrl
    }

    #[inline]
    pub const fn has_non_ctrl_modifiers(self) -> bool {
        self.any_alt() || self.any_shift() || self.any_win()
    }

    /// 仅对「启动粘贴时已按住且发键前仍持续按住」的修饰键族按发键前真实侧别做交集软释放，
    /// 避免误弹用户在等待期间新按下的热键修饰键。
    #[inline]
    pub const fn intersect(at_launch: Self, live_now: Self) -> Self {
        let alt_held = at_launch.any_alt() && live_now.any_alt();
        let shift_held = at_launch.any_shift() && live_now.any_shift();
        let ctrl_held = at_launch.any_ctrl() && live_now.any_ctrl();
        Self {
            lalt: alt_held && live_now.lalt,
            ralt: alt_held && live_now.ralt,
            generic_alt: alt_held && live_now.generic_alt,
            lshift: shift_held && live_now.lshift,
            rshift: shift_held && live_now.rshift,
            generic_shift: shift_held && live_now.generic_shift,
            lwin: at_launch.lwin && live_now.lwin,
            rwin: at_launch.rwin && live_now.rwin,
            lctrl: ctrl_held && live_now.lctrl,
            rctrl: ctrl_held && live_now.rctrl,
            generic_ctrl: ctrl_held && live_now.generic_ctrl,
        }
    }

    /// 汇总供 `KeyboardHookEngine::notify_modifiers_soft_released` 保活物理真态的修饰键掩码。
    #[inline]
    pub const fn soft_release_mask(self, include_ctrl: bool) -> u8 {
        let mut mask = 0u8;
        if self.any_alt() {
            mask |= APP_MOD_MASK_ALT;
        }
        if self.any_shift() {
            mask |= APP_MOD_MASK_SHIFT;
        }
        if self.any_win() {
            mask |= APP_MOD_MASK_WIN;
        }
        if include_ctrl && self.any_ctrl() {
            mask |= APP_MOD_MASK_CTRL;
        }
        mask
    }
}

fn make_kb_input(vk: u16, flags: KEYBD_EVENT_FLAGS, extra_info: usize) -> INPUT {
    let scan = if vk == VK_NONAME as u16 {
        0
    } else {
        unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC_CODE) as u16 }
    };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: extra_info,
            },
        },
    }
}

/// 纯函数：按真实左右侧别构造修饰键软释放序列（释放 Alt 前必前置 `0xFC` Down+Up 中和脉冲防菜单栏劫持）。
pub fn build_modifier_release_inputs(
    plan: ModifierKeySnapshot,
    include_generic_fallback: bool,
    include_ctrl: bool,
    suppress_alt_menu: bool,
    extra_info: usize,
) -> Vec<INPUT> {
    let mut inputs = Vec::with_capacity(12);
    if plan.any_alt() {
        if suppress_alt_menu {
            // Issue #153：软释放残留 Alt 之前必须前置 0xFC (VK_NONAME) Down+Up 中和脉冲
            inputs.push(make_kb_input(
                VK_NONAME as u16,
                KEYBD_EVENT_FLAGS(0),
                extra_info,
            ));
            inputs.push(make_kb_input(
                VK_NONAME as u16,
                KEYEVENTF_KEYUP,
                extra_info,
            ));
        }
        if plan.lalt {
            inputs.push(make_kb_input(VK_LMENU.0, KEYEVENTF_KEYUP, extra_info));
        }
        if plan.ralt {
            inputs.push(make_kb_input(
                VK_RMENU.0,
                KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY,
                extra_info,
            ));
        }
        if include_generic_fallback || (!plan.lalt && !plan.ralt) {
            inputs.push(make_kb_input(VK_MENU.0, KEYEVENTF_KEYUP, extra_info));
        }
    }
    if plan.any_shift() {
        if plan.lshift {
            inputs.push(make_kb_input(VK_LSHIFT.0, KEYEVENTF_KEYUP, extra_info));
        }
        if plan.rshift {
            inputs.push(make_kb_input(VK_RSHIFT.0, KEYEVENTF_KEYUP, extra_info));
        }
        if include_generic_fallback || (!plan.lshift && !plan.rshift) {
            inputs.push(make_kb_input(VK_SHIFT.0, KEYEVENTF_KEYUP, extra_info));
        }
    }
    if plan.lwin {
        inputs.push(make_kb_input(
            VK_LWIN.0,
            KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY,
            extra_info,
        ));
    }
    if plan.rwin {
        inputs.push(make_kb_input(
            VK_RWIN.0,
            KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY,
            extra_info,
        ));
    }
    if include_ctrl && plan.any_ctrl() {
        if plan.lctrl {
            inputs.push(make_kb_input(VK_LCONTROL.0, KEYEVENTF_KEYUP, extra_info));
        }
        if plan.rctrl {
            inputs.push(make_kb_input(
                VK_RCONTROL.0,
                KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY,
                extra_info,
            ));
        }
        if include_generic_fallback || (!plan.lctrl && !plan.rctrl) {
            inputs.push(make_kb_input(VK_CONTROL.0, KEYEVENTF_KEYUP, extra_info));
        }
    }
    inputs
}

/// 纯函数：构造纯净 `Ctrl+V` 4 步标准键击序列（带 `MapVirtualKeyW` 真实扫描码与内部标记）。
pub fn build_ctrl_v_only_inputs(extra_info: usize) -> Vec<INPUT> {
    vec![
        make_kb_input(VK_CONTROL.0, KEYBD_EVENT_FLAGS(0), extra_info),
        make_kb_input(b'V' as u16, KEYBD_EVENT_FLAGS(0), extra_info),
        make_kb_input(b'V' as u16, KEYEVENTF_KEYUP, extra_info),
        make_kb_input(VK_CONTROL.0, KEYEVENTF_KEYUP, extra_info),
    ]
}

/// 纯函数：按三类终端粘贴热键分流构造硬件扫描码键击序列：
/// - `1` (`ModernCtrlShiftV`)：`Ctrl+Shift+V`（Windows Terminal / WezTerm / Alacritty / Kitty / Warp 等）；
/// - `3` (`ShiftInsert`)：`Shift+Insert`（带 `KEYEVENTF_EXTENDEDKEY`，Mintty / PuTTY / Git Bash / Xshell）；
/// - `0` / `2` (`NotTerminal` / `LegacyCtrlV`)：标准 `Ctrl+V`。
pub fn build_terminal_paste_only_inputs(terminal_kind: u8, extra_info: usize) -> Vec<INPUT> {
    match terminal_kind {
        1 => vec![
            make_kb_input(VK_CONTROL.0, KEYBD_EVENT_FLAGS(0), extra_info),
            make_kb_input(VK_SHIFT.0, KEYBD_EVENT_FLAGS(0), extra_info),
            make_kb_input(b'V' as u16, KEYBD_EVENT_FLAGS(0), extra_info),
            make_kb_input(b'V' as u16, KEYEVENTF_KEYUP, extra_info),
            make_kb_input(VK_SHIFT.0, KEYEVENTF_KEYUP, extra_info),
            make_kb_input(VK_CONTROL.0, KEYEVENTF_KEYUP, extra_info),
        ],
        3 => vec![
            make_kb_input(VK_SHIFT.0, KEYBD_EVENT_FLAGS(0), extra_info),
            make_kb_input(VK_INSERT.0, KEYEVENTF_EXTENDEDKEY, extra_info),
            make_kb_input(
                VK_INSERT.0,
                KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY,
                extra_info,
            ),
            make_kb_input(VK_SHIFT.0, KEYEVENTF_KEYUP, extra_info),
        ],
        _ => build_ctrl_v_only_inputs(extra_info),
    }
}

/// 纯函数：构造高可靠 `Ctrl+V` 键击序列（带 `MapVirtualKeyW` 真实扫描码、释放 `VK_MENU` 前前置 `0xFC` 中和 Alt 菜单防吞键）。
pub fn build_ctrl_v_paste_inputs(
    release_alt: bool,
    release_shift: bool,
    release_lwin: bool,
    release_rwin: bool,
) -> Vec<INPUT> {
    let plan = ModifierKeySnapshot {
        generic_alt: release_alt,
        generic_shift: release_shift,
        lwin: release_lwin,
        rwin: release_rwin,
        ..Default::default()
    };
    let mut inputs = build_modifier_release_inputs(plan, false, false, true, TAG_INTERNAL_KB);
    inputs.extend(build_ctrl_v_only_inputs(TAG_INTERNAL_KB));
    inputs
}

/// 解析本次粘贴应归焦的合法外部目标句柄：
/// 1. 优先实时非自身合法前景窗；2. 回退 `previous_foreground_hwnd`；3. Z-Order 向下寻找可见非自身应用窗。
pub fn resolve_paste_target_hwnd(
    previous_foreground_hwnd: isize,
    self_clipboard_hwnd: Option<HWND>,
) -> Option<HWND> {
    let fg = unsafe { GetForegroundWindow() };
    if let Some(valid_fg) = normalize_valid_target_hwnd(fg, self_clipboard_hwnd) {
        return Some(valid_fg);
    }
    if previous_foreground_hwnd != 0 {
        let prev = HWND(previous_foreground_hwnd as *mut c_void);
        if let Some(valid_prev) = normalize_valid_target_hwnd(prev, self_clipboard_hwnd) {
            return Some(valid_prev);
        }
    }
    let anchor = self_clipboard_hwnd.or_else(|| {
        let raw = ACTIVE_CLIPBOARD_POPUP_HWND.load(Ordering::Acquire);
        (raw != 0).then_some(HWND(raw as *mut c_void))
    });
    find_fallback_target_window_below(anchor)
}

#[inline]
fn is_vk_down_async(vk: VIRTUAL_KEY) -> bool {
    (unsafe { GetAsyncKeyState(i32::from(vk.0)) } as u16 & 0x8000) != 0
}

/// 1:1 复刻 `main:ClipboardManager::sendCtrlVPasteAsync`：
/// 支持无焦点悬浮直贴快车道、3 级破前景锁 + 220ms 轮询（80ms 重试）、多进程 65ms 自适应回稳、
/// `showEpoch` 与前台防误贴双守卫、残留修饰键精准软释放 + `KeyboardHookEngine::notify_modifiers_soft_released`。
pub fn schedule_synthetic_ctrl_v_paste_v2(
    target_hwnd: isize,
    recovered_from_focus_loss: bool,
    keyboard_hook: Option<Arc<KeyboardHookEngine>>,
) {
    let self_clip = {
        let raw = ACTIVE_CLIPBOARD_POPUP_HWND.load(Ordering::Acquire);
        (raw != 0).then_some(HWND(raw as *mut c_void))
    };
    let resolved_target = if target_hwnd != 0 {
        normalize_valid_target_hwnd(HWND(target_hwnd as *mut c_void), self_clip)
    } else {
        None
    }
    .or_else(|| resolve_paste_target_hwnd(0, self_clip));

    let Some(resolved) = resolved_target else {
        t3k_warn!("ClipboardPaste: 未找到有效可见目标窗口，已更新剪贴板但不自动发送 Ctrl+V");
        return;
    };

    let mut target_pid = 0u32;
    unsafe {
        let _ = GetWindowThreadProcessId(resolved, Some(&mut target_pid));
    }
    let same_process = target_pid != 0 && target_pid == unsafe { GetCurrentProcessId() };
    let target_exe = query_exe_name_for_hwnd(resolved).unwrap_or_default();
    let already_active = is_target_foreground_active(resolved);

    let launch_epoch = POPUP_SHOW_EPOCH_HINT.load(Ordering::Acquire);
    let mods_at_launch = ModifierKeySnapshot::sample_live();
    let target_raw = resolved.0 as isize;

    let _ = thread::Builder::new()
        .name("t3k-clip-paste".to_string())
        .spawn(move || {
            let target = HWND(target_raw as *mut c_void);
            if !unsafe { IsWindow(Some(target)).as_bool() } {
                return;
            }
            let post_focus_settle_ms = resolve_post_focus_settle_delay_ms(&target_exe, same_process);
            let mut target_active = already_active;

            if already_active && !recovered_from_focus_loss {
                // 无焦点悬浮快车道：等双击/单击左键抬起（上限 40ms），多进程 Web/Electron 宿主保底 40ms 防 DOM 焦点回稳竞态
                for _ in 0..5 {
                    if !is_vk_down_async(VK_LBUTTON) {
                        break;
                    }
                    thread::sleep(Duration::from_millis(8));
                }
                let fast_lane_ms = resolve_focus_free_fast_lane_delay_ms(&target_exe, same_process);
                thread::sleep(Duration::from_millis(fast_lane_ms));
            } else if already_active && recovered_from_focus_loss {
                for _ in 0..5 {
                    if !is_vk_down_async(VK_LBUTTON) {
                        break;
                    }
                    thread::sleep(Duration::from_millis(8));
                }
                thread::sleep(Duration::from_millis(post_focus_settle_ms));
            } else {
                // 让 GPUI 侧隐藏/取消激活完成半拍再归焦目标窗
                thread::sleep(Duration::from_millis(18));
                let _ = activate_window_foreground(target);
                let mut retry_tried = false;
                let mut waited = 0u64;
                while waited < 220 {
                    if is_target_foreground_active(target) {
                        target_active = true;
                        break;
                    }
                    if !retry_tried && waited >= 80 {
                        retry_tried = true;
                        let _ = activate_window_foreground(target);
                    }
                    thread::sleep(Duration::from_millis(10));
                    waited += 10;
                }
                if !target_active {
                    target_active = is_target_foreground_active(target);
                }
                thread::sleep(Duration::from_millis(post_focus_settle_ms));
            }

            // 发键前双安全守卫：若等待期间剪贴板已重开，或前台仍为剪贴板自身，立即中止防误贴！
            if POPUP_SHOW_EPOCH_HINT.load(Ordering::Acquire) > launch_epoch {
                t3k_info!("ClipboardPaste: 等待期间剪贴板已重开，安全中止自动 Ctrl+V (target={target_exe})");
                return;
            }
            let fg_now = unsafe { GetForegroundWindow() };
            if !fg_now.0.is_null() && is_clipboard_popup_hwnd(fg_now) {
                t3k_warn!("ClipboardPaste: 前台仍停留在剪贴板窗自身，中止自动 Ctrl+V (target={target_exe})");
                return;
            }

            // 二阶段修饰键侧别软释放：
            // 当用户按住 VK_LMENU (Alt+1) 或 VK_LSHIFT (Shift+Enter) 尚未松手时，
            // 先按真实侧别释放修饰键（含前置 0xFC 消 Alt 菜单），留出 10ms 让 win32k 与目标线程
            // 同步清除逻辑修饰位，必要时追加通用键兜底释放，最后再发纯净 Ctrl+V。
            let release_plan =
                ModifierKeySnapshot::intersect(mods_at_launch, ModifierKeySnapshot::sample_live());
            let soft_mask = release_plan.soft_release_mask(false);
            let mut stage1_sent = 0u32;
            let mut stage1_total = 0usize;
            if soft_mask != 0 {
                if let Some(ref kb) = keyboard_hook {
                    kb.notify_modifiers_soft_released(soft_mask, monotonic_ms());
                }
                let stage1 = build_modifier_release_inputs(
                    release_plan,
                    false,
                    false,
                    true,
                    TAG_INTERNAL_KB,
                );
                stage1_total = stage1.len();
                if !stage1.is_empty() {
                    stage1_sent =
                        unsafe { SendInput(&stage1, std::mem::size_of::<INPUT>() as i32) };
                    thread::sleep(Duration::from_millis(10));
                    let residual = ModifierKeySnapshot::intersect(
                        mods_at_launch,
                        ModifierKeySnapshot::sample_live(),
                    );
                    if residual.has_non_ctrl_modifiers() {
                        if let Some(ref kb) = keyboard_hook {
                            kb.notify_modifiers_soft_released(
                                residual.soft_release_mask(false),
                                monotonic_ms(),
                            );
                        }
                        let fallback = build_modifier_release_inputs(
                            residual,
                            true,
                            false,
                            true,
                            TAG_INTERNAL_KB,
                        );
                        if !fallback.is_empty() {
                            let _ = unsafe {
                                SendInput(&fallback, std::mem::size_of::<INPUT>() as i32)
                            };
                            thread::sleep(Duration::from_millis(8));
                        }
                    }
                }
            }

            let ctrl_v = build_ctrl_v_only_inputs(TAG_INTERNAL_KB);
            let sent = unsafe { SendInput(&ctrl_v, std::mem::size_of::<INPUT>() as i32) };
            t3k_info!(
                "ClipboardPaste: 已投递自动 Ctrl+V (target={target_exe}, fgReady={target_active}, recovered={recovered_from_focus_loss}, softMask=0x{soft_mask:X}, modRel={stage1_sent}/{stage1_total}, sent={sent}/{})",
                ctrl_v.len()
            );
        });
}

/// 1:1 复刻 `main:ClipboardManager::sendSynthesizedComboToTarget`（供粘贴队列单发与自动连填使用）：
/// - `with_ctrl == true` 且物理 `Ctrl` 已按下时，不额外补发 `Ctrl` Down/Up，实现按住 Ctrl 连敲 V 丝滑连射；
/// - 软释放 `Alt/Shift/Win` 前先通过 `KeyboardHookEngine::notify_modifiers_soft_released` 保活物理真态并注入 `0xFC` 消 Alt 菜单。
pub fn send_synthesized_combo_to_target(
    target_hwnd_raw: isize,
    key_vk: u16,
    with_ctrl: bool,
    suppress_alt_menu: bool,
    keyboard_hook: Option<&KeyboardHookEngine>,
) -> bool {
    let self_clip = {
        let raw = ACTIVE_CLIPBOARD_POPUP_HWND.load(Ordering::Acquire);
        (raw != 0).then_some(HWND(raw as *mut c_void))
    };
    let resolved = if target_hwnd_raw != 0 {
        normalize_valid_target_hwnd(HWND(target_hwnd_raw as *mut c_void), self_clip)
    } else {
        None
    }
    .or_else(|| resolve_paste_target_hwnd(0, self_clip));

    let Some(target) = resolved else {
        t3k_warn!("PasteQueue: 无合法目标窗口，跳过合成发键 vk=0x{key_vk:X}");
        return false;
    };

    if !is_target_foreground_active(target) {
        let _ = activate_window_foreground(target);
        for _ in 0..15 {
            if is_target_foreground_active(target) {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        thread::sleep(Duration::from_millis(18));
    }

    let fg_now = unsafe { GetForegroundWindow() };
    if !fg_now.0.is_null() {
        let cls = query_window_class_name(fg_now);
        if is_clipboard_popup_hwnd(fg_now) || cls == "Tools3000_PasteQueueOverlay" {
            t3k_warn!("PasteQueue: 前台仍为内部浮层，中止发键");
            return false;
        }
    }

    let live_mods = ModifierKeySnapshot::sample_live();
    let ctrl_already_down = live_mods.any_ctrl();
    let soft_mods = live_mods.soft_release_mask(!with_ctrl);
    if soft_mods != 0
        && let Some(kb) = keyboard_hook
    {
        kb.notify_modifiers_soft_released(soft_mods, monotonic_ms());
    }

    let mod_release = build_modifier_release_inputs(
        live_mods,
        false,
        !with_ctrl,
        suppress_alt_menu,
        TAG_INTERNAL_PASTE_QUEUE,
    );
    if !mod_release.is_empty() {
        let _ = unsafe { SendInput(&mod_release, std::mem::size_of::<INPUT>() as i32) };
        thread::sleep(Duration::from_millis(10));
    }

    let mut inputs = Vec::with_capacity(4);
    if with_ctrl {
        if !ctrl_already_down {
            inputs.push(make_kb_input(
                VK_CONTROL.0,
                KEYBD_EVENT_FLAGS(0),
                TAG_INTERNAL_PASTE_QUEUE,
            ));
        }
        inputs.push(make_kb_input(
            key_vk,
            KEYBD_EVENT_FLAGS(0),
            TAG_INTERNAL_PASTE_QUEUE,
        ));
        inputs.push(make_kb_input(
            key_vk,
            KEYEVENTF_KEYUP,
            TAG_INTERNAL_PASTE_QUEUE,
        ));
        if !ctrl_already_down {
            inputs.push(make_kb_input(
                VK_CONTROL.0,
                KEYEVENTF_KEYUP,
                TAG_INTERNAL_PASTE_QUEUE,
            ));
        }
    } else {
        inputs.push(make_kb_input(
            key_vk,
            KEYBD_EVENT_FLAGS(0),
            TAG_INTERNAL_PASTE_QUEUE,
        ));
        inputs.push(make_kb_input(
            key_vk,
            KEYEVENTF_KEYUP,
            TAG_INTERNAL_PASTE_QUEUE,
        ));
    }

    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    sent as usize == inputs.len()
}

// ── 单后台串行粘贴队列投递管线（杜绝快速连按覆盖竞态） ──

enum QueueDeliveryTask {
    SinglePaste {
        coord: Arc<P1RuntimeCoordinator>,
        item: PasteQueueItem,
        plain_text: bool,
        target_hwnd: isize,
        initial_delay_ms: u64,
    },
    AutoFillTab {
        coord: Arc<P1RuntimeCoordinator>,
        plain_text: bool,
        target_hwnd: isize,
        tab_delay_ms: u32,
        generation: u64,
        initial_delay_ms: u64,
    },
}

struct QueueDeliveryHub {
    queue: Mutex<VecDeque<QueueDeliveryTask>>,
    cv: Condvar,
    started: AtomicBool,
    auto_fill_gen: AtomicU64,
}

fn queue_delivery_hub() -> &'static QueueDeliveryHub {
    static HUB: OnceLock<QueueDeliveryHub> = OnceLock::new();
    HUB.get_or_init(|| QueueDeliveryHub {
        queue: Mutex::new(VecDeque::new()),
        cv: Condvar::new(),
        started: AtomicBool::new(false),
        auto_fill_gen: AtomicU64::new(1),
    })
}

fn ensure_queue_delivery_worker_started() {
    let hub = queue_delivery_hub();
    if hub
        .started
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let _ = thread::Builder::new()
        .name("t3k-queue-delivery".to_string())
        .spawn(|| {
            let hub = queue_delivery_hub();
            loop {
                let task = {
                    let mut guard = hub.queue.lock().unwrap_or_else(|p| p.into_inner());
                    while guard.is_empty() {
                        guard = hub.cv.wait(guard).unwrap_or_else(|p| p.into_inner());
                    }
                    guard.pop_front()
                };
                let Some(task) = task else {
                    continue;
                };
                execute_queue_delivery_task(task);
            }
        });
}

fn write_queue_item_locked(
    coord: &P1RuntimeCoordinator,
    item: &PasteQueueItem,
    plain_text: bool,
) -> bool {
    if item.is_inline_text() {
        let txt = if !item.inline_text.is_empty() {
            item.inline_text.as_str()
        } else {
            item.preview.as_str()
        };
        if txt.is_empty() {
            return false;
        }
        return write_text_and_rich_to_os_clipboard(coord.clipboard_mgr(), txt, None, None);
    }
    let Some(hist) = coord.clipboard_mgr().get_item_json(item.history_id) else {
        return false;
    };
    write_history_item_to_os_clipboard(coord.clipboard_mgr(), &hist, plain_text)
}

fn execute_queue_delivery_task(task: QueueDeliveryTask) {
    match task {
        QueueDeliveryTask::SinglePaste {
            coord,
            item,
            plain_text,
            target_hwnd,
            initial_delay_ms,
        } => {
            if initial_delay_ms > 0 {
                thread::sleep(Duration::from_millis(initial_delay_ms));
            }
            if !write_queue_item_locked(&coord, &item, plain_text) {
                t3k_warn!(
                    "PasteQueue: 写入队列条目至剪贴板失败 (history_id={})",
                    item.history_id
                );
                return;
            }
            thread::sleep(Duration::from_millis(15));
            let _ = send_synthesized_combo_to_target(
                target_hwnd,
                b'V' as u16,
                true,
                true,
                Some(coord.keyboard_hook()),
            );
            // 60ms 消费缓冲窗口，杜绝连按覆盖竞态
            thread::sleep(Duration::from_millis(60));
        }
        QueueDeliveryTask::AutoFillTab {
            coord,
            plain_text,
            target_hwnd,
            tab_delay_ms,
            generation,
            initial_delay_ms,
        } => {
            const MAX_AUTO_FILL_STEPS: usize = 50;
            let delay_ms = u64::from(tab_delay_ms.clamp(25, 500));
            let hub = queue_delivery_hub();

            coord.clipboard_mgr().paste_queue().set_auto_filling(true);
            let _ = crate::clipboard_ui_bridge::sync_paste_queue_state_everywhere(&coord);

            if initial_delay_ms > 0 {
                thread::sleep(Duration::from_millis(initial_delay_ms));
            }

            let mut steps = 0usize;
            while hub.auto_fill_gen.load(Ordering::Acquire) == generation
                && steps < MAX_AUTO_FILL_STEPS
            {
                let (popped, completed) = coord.clipboard_mgr().paste_queue().consume_next();
                let Some(item) = popped else {
                    break;
                };
                let _ = crate::clipboard_ui_bridge::sync_paste_queue_state_everywhere(&coord);
                if !write_queue_item_locked(&coord, &item, plain_text) {
                    break;
                }
                thread::sleep(Duration::from_millis(15));
                if hub.auto_fill_gen.load(Ordering::Acquire) != generation {
                    break;
                }
                if !send_synthesized_combo_to_target(
                    target_hwnd,
                    b'V' as u16,
                    true,
                    true,
                    Some(coord.keyboard_hook()),
                ) {
                    break;
                }
                steps += 1;
                thread::sleep(Duration::from_millis(delay_ms));
                if completed
                    || hub.auto_fill_gen.load(Ordering::Acquire) != generation
                    || !coord.clipboard_mgr().paste_queue().has_pending_fast()
                {
                    break;
                }
                let _ = send_synthesized_combo_to_target(
                    target_hwnd,
                    VK_TAB.0,
                    false,
                    true,
                    Some(coord.keyboard_hook()),
                );
                thread::sleep(Duration::from_millis(35));
            }

            coord.clipboard_mgr().paste_queue().set_auto_filling(false);
            let _ = crate::clipboard_ui_bridge::sync_paste_queue_state_everywhere(&coord);
        }
    }
}

/// 推入单条粘贴队列投递任务至串行后台 worker（绝不并发行抢锁覆盖）。
pub fn enqueue_serial_queue_single_paste(
    coord: Arc<P1RuntimeCoordinator>,
    item: PasteQueueItem,
    plain_text: bool,
    target_hwnd: isize,
    initial_delay_ms: u64,
) {
    ensure_queue_delivery_worker_started();
    let hub = queue_delivery_hub();
    {
        let mut g = hub.queue.lock().unwrap_or_else(|p| p.into_inner());
        g.push_back(QueueDeliveryTask::SinglePaste {
            coord,
            item,
            plain_text,
            target_hwnd,
            initial_delay_ms,
        });
    }
    hub.cv.notify_one();
}

/// 推入自动 Tab 连填任务至串行后台 worker，返回新代际号。
pub fn enqueue_serial_queue_auto_fill_tab(
    coord: Arc<P1RuntimeCoordinator>,
    plain_text: bool,
    target_hwnd: isize,
    tab_delay_ms: u32,
    initial_delay_ms: u64,
) -> u64 {
    ensure_queue_delivery_worker_started();
    let hub = queue_delivery_hub();
    let next_gen = hub.auto_fill_gen.fetch_add(1, Ordering::AcqRel) + 1;
    {
        let mut g = hub.queue.lock().unwrap_or_else(|p| p.into_inner());
        g.clear();
        g.push_back(QueueDeliveryTask::AutoFillTab {
            coord,
            plain_text,
            target_hwnd,
            tab_delay_ms,
            generation: next_gen,
            initial_delay_ms,
        });
    }
    hub.cv.notify_one();
    next_gen
}

/// 毫秒级中止正在运行的自动连填并清空排队中的未执行投递任务。
pub fn cancel_serial_queue_delivery(clear_pending: bool) {
    let hub = queue_delivery_hub();
    hub.auto_fill_gen.fetch_add(1, Ordering::AcqRel);
    if clear_pending {
        let mut g = hub.queue.lock().unwrap_or_else(|p| p.into_inner());
        g.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn post_focus_settle_delay_classifies_multiprocess_hosts_and_native_apps() {
        assert_eq!(resolve_post_focus_settle_delay_ms("notepad.exe", true), 35);
        assert_eq!(resolve_post_focus_settle_delay_ms("C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe", false), 65);
        assert_eq!(resolve_post_focus_settle_delay_ms("msedge.exe", false), 65);
        assert_eq!(resolve_post_focus_settle_delay_ms("Code.exe", false), 65);
        assert_eq!(resolve_post_focus_settle_delay_ms("Cursor.exe", false), 65);
        assert_eq!(resolve_post_focus_settle_delay_ms("WeChat.exe", false), 65);
        assert_eq!(resolve_post_focus_settle_delay_ms("notepad.exe", false), 25);
        assert_eq!(resolve_post_focus_settle_delay_ms("", false), 25);
    }

    #[test]
    fn build_ctrl_v_paste_inputs_prepends_vk_noname_before_alt_release_and_sets_internal_tag() {
        let plain = build_ctrl_v_paste_inputs(false, false, false, false);
        assert_eq!(plain.len(), 4);
        unsafe {
            assert_eq!(plain[0].Anonymous.ki.wVk, VK_CONTROL);
            assert_eq!(plain[1].Anonymous.ki.wVk, VIRTUAL_KEY(b'V' as u16));
            assert_eq!(plain[2].Anonymous.ki.dwFlags, KEYEVENTF_KEYUP);
            assert_eq!(plain[3].Anonymous.ki.wVk, VK_CONTROL);
            assert_eq!(plain[3].Anonymous.ki.dwFlags, KEYEVENTF_KEYUP);
            for inp in &plain {
                assert_eq!(inp.Anonymous.ki.dwExtraInfo, TAG_INTERNAL_KB);
            }
        }

        let with_alt_shift = build_ctrl_v_paste_inputs(true, true, false, false);
        // 0xFC down + 0xFC up + VK_MENU up + VK_SHIFT up + Ctrl+V (4) = 8
        assert_eq!(with_alt_shift.len(), 8);
        unsafe {
            assert_eq!(with_alt_shift[0].Anonymous.ki.wVk, VIRTUAL_KEY(VK_NONAME as u16));
            assert_eq!(with_alt_shift[0].Anonymous.ki.dwFlags, KEYBD_EVENT_FLAGS(0));
            assert_eq!(with_alt_shift[1].Anonymous.ki.wVk, VIRTUAL_KEY(VK_NONAME as u16));
            assert_eq!(with_alt_shift[1].Anonymous.ki.dwFlags, KEYEVENTF_KEYUP);
            assert_eq!(with_alt_shift[2].Anonymous.ki.wVk, VK_MENU);
            assert_eq!(with_alt_shift[2].Anonymous.ki.dwFlags, KEYEVENTF_KEYUP);
            assert_eq!(with_alt_shift[3].Anonymous.ki.wVk, VK_SHIFT);
            assert_eq!(with_alt_shift[3].Anonymous.ki.dwFlags, KEYEVENTF_KEYUP);
        }
    }

    #[test]
    fn modifier_release_inputs_release_exact_side_vks_for_held_alt_and_shift() {
        // 1. E2E r7 Step 1 核心回归：按住 VK_LMENU (Alt+1) 必须先注 0xFC 再精准释 VK_LMENU
        let lalt_held = ModifierKeySnapshot {
            lalt: true,
            generic_alt: true,
            ..Default::default()
        };
        let stage1 = build_modifier_release_inputs(lalt_held, false, false, true, TAG_INTERNAL_KB);
        assert_eq!(stage1.len(), 3);
        unsafe {
            assert_eq!(stage1[0].Anonymous.ki.wVk, VIRTUAL_KEY(VK_NONAME as u16));
            assert_eq!(stage1[0].Anonymous.ki.dwFlags, KEYBD_EVENT_FLAGS(0));
            assert_eq!(stage1[1].Anonymous.ki.wVk, VIRTUAL_KEY(VK_NONAME as u16));
            assert_eq!(stage1[1].Anonymous.ki.dwFlags, KEYEVENTF_KEYUP);
            assert_eq!(stage1[2].Anonymous.ki.wVk, VK_LMENU);
            assert_eq!(stage1[2].Anonymous.ki.dwFlags, KEYEVENTF_KEYUP);
        }
        assert_eq!(lalt_held.soft_release_mask(false), APP_MOD_MASK_ALT);

        // 2. 右 Alt (VK_RMENU) 必须带 KEYEVENTF_EXTENDEDKEY，右/左 Shift 分别释 VK_LSHIFT/VK_RSHIFT
        let ralt_lshift = ModifierKeySnapshot {
            ralt: true,
            generic_alt: true,
            lshift: true,
            rshift: true,
            generic_shift: true,
            lwin: true,
            ..Default::default()
        };
        let rel = build_modifier_release_inputs(ralt_lshift, false, false, true, TAG_INTERNAL_KB);
        // 0xFC(2) + VK_RMENU(1) + VK_LSHIFT(1) + VK_RSHIFT(1) + VK_LWIN(1) = 6
        assert_eq!(rel.len(), 6);
        unsafe {
            assert_eq!(rel[2].Anonymous.ki.wVk, VK_RMENU);
            assert_eq!(
                rel[2].Anonymous.ki.dwFlags,
                KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY
            );
            assert_eq!(rel[3].Anonymous.ki.wVk, VK_LSHIFT);
            assert_eq!(rel[3].Anonymous.ki.dwFlags, KEYEVENTF_KEYUP);
            assert_eq!(rel[4].Anonymous.ki.wVk, VK_RSHIFT);
            assert_eq!(rel[4].Anonymous.ki.dwFlags, KEYEVENTF_KEYUP);
            assert_eq!(rel[5].Anonymous.ki.wVk, VK_LWIN);
            assert_eq!(
                rel[5].Anonymous.ki.dwFlags,
                KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY
            );
        }

        // 3. 启动未按 Alt、等待期用户新按 Alt 时，交集必须为空（严禁误弹新按修饰键）
        let none_at_launch = ModifierKeySnapshot::default();
        let intersect_new = ModifierKeySnapshot::intersect(none_at_launch, lalt_held);
        assert!(!intersect_new.any_alt());
        assert_eq!(intersect_new.soft_release_mask(false), 0);

        // 4. 兜底轮（include_generic_fallback = true）同时释放侧别与通用 VK，彻底清零残留
        let fallback = build_modifier_release_inputs(lalt_held, true, false, true, TAG_INTERNAL_KB);
        assert_eq!(fallback.len(), 4);
        unsafe {
            assert_eq!(fallback[2].Anonymous.ki.wVk, VK_LMENU);
            assert_eq!(fallback[3].Anonymous.ki.wVk, VK_MENU);
        }

        // 5. 纯净 Ctrl+V 第二阶段序列严格为 4 步且带 TAG_INTERNAL_KB
        let ctrl_v = build_ctrl_v_only_inputs(TAG_INTERNAL_KB);
        assert_eq!(ctrl_v.len(), 4);
        unsafe {
            assert_eq!(ctrl_v[0].Anonymous.ki.wVk, VK_CONTROL);
            assert_eq!(ctrl_v[1].Anonymous.ki.wVk, VIRTUAL_KEY(b'V' as u16));
            assert_eq!(ctrl_v[2].Anonymous.ki.wVk, VIRTUAL_KEY(b'V' as u16));
            assert_eq!(ctrl_v[2].Anonymous.ki.dwFlags, KEYEVENTF_KEYUP);
            assert_eq!(ctrl_v[3].Anonymous.ki.wVk, VK_CONTROL);
            assert_eq!(ctrl_v[3].Anonymous.ki.dwFlags, KEYEVENTF_KEYUP);
        }
    }

    #[test]
    fn activate_window_foreground_never_calls_set_focus_on_external_root_window() {
        // 防回归守卫：activate_window_foreground 必须保持与 main 一致，绝不调用 SetFocus 抢走外部子编辑框焦点
        let src = include_str!("clipboard_win32_focus.rs");
        let start = src
            .find("pub fn activate_window_foreground(")
            .expect("activate_window_foreground exists");
        let end = src
            .find("pub fn resolve_post_focus_settle_delay_ms(")
            .expect("resolve_post_focus_settle_delay_ms exists");
        let body = &src[start..end];
        assert!(
            !body.contains("SetFocus("),
            "activate_window_foreground must not call SetFocus on external top-level windows"
        );
        assert!(
            !body.contains("ensure_target_window_keyboard_focus("),
            "ensure_target_window_keyboard_focus belongs only in clear_no_activate_style_and_activate_foreground"
        );
    }

    #[test]
    fn focus_free_fast_lane_elevates_multiprocess_web_hosts_to_40ms() {
        assert_eq!(resolve_focus_free_fast_lane_delay_ms("antigravity.exe", false), 40);
        assert_eq!(resolve_focus_free_fast_lane_delay_ms(r"C:\Apps\Cursor.exe", false), 40);
        assert_eq!(resolve_focus_free_fast_lane_delay_ms("chrome.exe", false), 40);
        assert_eq!(resolve_focus_free_fast_lane_delay_ms("wechat.exe", false), 40);
        assert_eq!(resolve_focus_free_fast_lane_delay_ms("notepad.exe", false), 15);
        assert_eq!(resolve_focus_free_fast_lane_delay_ms("antigravity.exe", true), 15);
    }

    #[test]
    fn terminal_paste_chord_inputs_emit_exact_sequences_for_all_three_families() {
        // 1. ModernCtrlShiftV -> 6 步 Ctrl+Shift+V
        let modern = build_terminal_paste_only_inputs(1, TAG_INTERNAL_KB);
        assert_eq!(modern.len(), 6);
        unsafe {
            assert_eq!(modern[0].Anonymous.ki.wVk, VK_CONTROL);
            assert_eq!(modern[1].Anonymous.ki.wVk, VK_SHIFT);
            assert_eq!(modern[2].Anonymous.ki.wVk, VIRTUAL_KEY(b'V' as u16));
            assert_eq!(modern[3].Anonymous.ki.dwFlags, KEYEVENTF_KEYUP);
            assert_eq!(modern[4].Anonymous.ki.wVk, VK_SHIFT);
            assert_eq!(modern[5].Anonymous.ki.wVk, VK_CONTROL);
        }

        // 2. ShiftInsert -> 4 步 Shift+Insert（带 KEYEVENTF_EXTENDEDKEY）
        let shift_ins = build_terminal_paste_only_inputs(3, TAG_INTERNAL_KB);
        assert_eq!(shift_ins.len(), 4);
        unsafe {
            assert_eq!(shift_ins[0].Anonymous.ki.wVk, VK_SHIFT);
            assert_eq!(shift_ins[1].Anonymous.ki.wVk, VK_INSERT);
            assert_eq!(shift_ins[1].Anonymous.ki.dwFlags, KEYEVENTF_EXTENDEDKEY);
            assert_eq!(shift_ins[2].Anonymous.ki.wVk, VK_INSERT);
            assert_eq!(
                shift_ins[2].Anonymous.ki.dwFlags,
                KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY
            );
            assert_eq!(shift_ins[3].Anonymous.ki.wVk, VK_SHIFT);
        }

        // 3. LegacyCtrlV / NotTerminal -> 4 步标准 Ctrl+V
        assert_eq!(build_terminal_paste_only_inputs(2, TAG_INTERNAL_KB).len(), 4);
        assert_eq!(build_terminal_paste_only_inputs(0, TAG_INTERNAL_KB).len(), 4);
    }
}
