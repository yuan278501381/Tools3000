// ─────────────────────────────────────────────────────────────────────────────
// power_monitor.rs — 显示器息屏与系统电源状态零开销监听 (Issue #367)
//
// 根因防护：
//   Windows 息屏 (SC_MONITORPOWER / GUID_CONSOLE_DISPLAY_STATE = 0) 后无垂直同步信号，
//   驻留的隐藏/后台 GPUI SwapChain 若持续请求帧或参与 DWM 合成，会在部分显卡驱动上
//   触发 dwm.exe 单核满载、风扇全速。本模块通过极轻量 HWND_MESSAGE 消息窗口订阅
//   RegisterPowerSettingNotification(GUID_CONSOLE_DISPLAY_STATE) 与休眠唤醒广播，
//   息屏瞬间无损暂停自有窗口合成并驱动上层治理协程立即销毁隐藏 SwapChain / 退场。
// ─────────────────────────────────────────────────────────────────────────────

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use windows::core::{w, GUID};
use windows::Win32::Foundation::{HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{
    RegisterPowerSettingNotification, UnregisterPowerSettingNotification, POWERBROADCAST_SETTING,
};
use windows::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    RegisterClassW, ShowWindowAsync, TranslateMessage, DEVICE_NOTIFY_WINDOW_HANDLE, HWND_MESSAGE,
    MSG, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, PBT_APMSUSPEND, PBT_POWERSETTINGCHANGE,
    SW_SHOWNOACTIVATE, WINDOW_EX_STYLE, WINDOW_STYLE, WM_DESTROY, WM_POWERBROADCAST, WNDCLASSW,
};

use crate::window_shell::{find_own_window_by_title_pub, hide_own_window_by_title};

static MONITOR_STARTED: AtomicBool = AtomicBool::new(false);
static DISPLAY_POWER_OFF: AtomicBool = AtomicBool::new(false);
static TRANSITION_STATE: OnceLock<Mutex<Option<bool>>> = OnceLock::new();
static SUSPENDED_TITLES: OnceLock<Mutex<Vec<&'static str>>> = OnceLock::new();
static STATE_APPLY_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

fn transition_slot() -> &'static Mutex<Option<bool>> {
    TRANSITION_STATE.get_or_init(|| Mutex::new(None))
}

fn suspended_titles_slot() -> &'static Mutex<Vec<&'static str>> {
    SUSPENDED_TITLES.get_or_init(|| Mutex::new(Vec::new()))
}

fn state_apply_lock() -> &'static Mutex<()> {
    STATE_APPLY_LOCK.get_or_init(|| Mutex::new(()))
}

/// 纯函数：将 GUID_CONSOLE_DISPLAY_STATE 数据字节解析为显示器是否处于关闭态
/// (0 = Off, 1 = On, 2 = Dimmed)
pub fn classify_console_display_state(state_value: u32) -> bool {
    state_value == 0
}

/// 当前显示器是否处于息屏或系统挂起态
pub fn is_display_power_off() -> bool {
    DISPLAY_POWER_OFF.load(Ordering::Acquire)
}

/// 消费一次待处理的息屏/亮屏状态切换事件（Some(true)=进入息屏, Some(false)=恢复亮屏）
pub fn take_display_power_transition() -> Option<bool> {
    transition_slot().lock().ok().and_then(|mut g| g.take())
}

/// 记录在息屏瞬间被无损隐藏的可见窗口标题（供亮屏后 0ms 恢复原状）
pub fn record_suspended_visible_titles(titles: &[&'static str]) {
    if let Ok(mut g) = suspended_titles_slot().lock() {
        for &t in titles {
            if !g.contains(&t) {
                g.push(t);
            }
        }
    }
}

fn remove_suspended_visible_title(title: &str) {
    if let Ok(mut g) = suspended_titles_slot().lock() {
        g.retain(|&t| t != title);
    }
}

/// 查询指定窗口标题是否因息屏前原本可见而被暂停合成（供 L1/L3 内存治理跳过误销毁）
pub(crate) fn is_title_suspended_for_display_off(title: &str) -> bool {
    suspended_titles_slot()
        .lock()
        .map(|g| g.contains(&title))
        .unwrap_or(false)
}

/// 亮屏瞬间立即恢复此前被息屏暂停合成的可见窗口（异步投递防止后台线程跨线程同步阻塞，不抢焦点）
pub fn restore_suspended_visible_windows() {
    let titles: Vec<&'static str> = suspended_titles_slot()
        .lock()
        .map(|mut g| std::mem::take(&mut *g))
        .unwrap_or_default();
    for title in titles {
        if let Some(hwnd) = find_own_window_by_title_pub(title) {
            unsafe {
                let _ = ShowWindowAsync(hwnd, SW_SHOWNOACTIVATE);
            }
        }
    }
}

pub fn has_suspended_visible_windows() -> bool {
    suspended_titles_slot()
        .lock()
        .map(|g| !g.is_empty())
        .unwrap_or(false)
}

pub(crate) fn apply_display_power_state_with<FVis, FHide, FRestore>(
    off: bool,
    managed_titles: &[&'static str],
    mut is_visible: FVis,
    mut hide_window: FHide,
    mut restore_windows: FRestore,
) where
    FVis: FnMut(&'static str) -> bool,
    FHide: FnMut(&'static str) -> bool,
    FRestore: FnMut(),
{
    let _apply_guard = state_apply_lock().lock().unwrap_or_else(|e| e.into_inner());
    let prev = DISPLAY_POWER_OFF.load(Ordering::Acquire);
    if prev == off {
        return;
    }
    if off {
        // 严格顺序防 TOCTOU：
        // 1. 先探测并记录所有息屏前可见的自有窗口标题到 SUSPENDED_TITLES；
        // 2. 再调用隐藏（若隐藏失败则立即从 SUSPENDED_TITLES 回滚该标题）；
        // 3. 最后才写入 DISPLAY_POWER_OFF = true，彻底封死并发内存治理 tick 的误杀窗口。
        let visible_titles: Vec<&'static str> = managed_titles
            .iter()
            .copied()
            .filter(|&title| is_visible(title))
            .collect();
        if !visible_titles.is_empty() {
            record_suspended_visible_titles(&visible_titles);
            for title in visible_titles {
                if !hide_window(title) {
                    remove_suspended_visible_title(title);
                }
            }
        }
        if let Ok(mut slot) = transition_slot().lock() {
            *slot = Some(true);
        }
        DISPLAY_POWER_OFF.store(true, Ordering::Release);
    } else {
        // 亮屏边沿先撤销息屏标志，再异步恢复此前暂挂的可见窗口，防止并发治理误判退场
        if let Ok(mut slot) = transition_slot().lock() {
            *slot = Some(false);
        }
        DISPLAY_POWER_OFF.store(false, Ordering::Release);
        restore_windows();
    }
}

/// 将外部息屏/亮屏通知应用至全局状态（仅在真实边沿切换时触发副作用）
pub fn apply_display_power_state(off: bool, managed_titles: &[&'static str]) {
    apply_display_power_state_with(
        off,
        managed_titles,
        crate::window_shell::is_own_window_visible,
        hide_own_window_by_title,
        restore_suspended_visible_windows,
    );
}

unsafe extern "system" fn power_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_POWERBROADCAST {
        let pbt = wparam.0 as u32;
        if pbt == PBT_POWERSETTINGCHANGE && lparam.0 != 0 {
            let setting = unsafe { &*(lparam.0 as *const POWERBROADCAST_SETTING) };
            if setting.PowerSetting == GUID_CONSOLE_DISPLAY_STATE && setting.DataLength >= 1 {
                let val = setting.Data[0] as u32;
                let off = classify_console_display_state(val);
                apply_display_power_state(off, crate::managed_suspendable_titles());
            }
        } else if pbt == PBT_APMSUSPEND {
            apply_display_power_state(true, crate::managed_suspendable_titles());
        } else if pbt == PBT_APMRESUMEAUTOMATIC || pbt == PBT_APMRESUMESUSPEND {
            apply_display_power_state(false, crate::managed_suspendable_titles());
        }
        return LRESULT(1);
    }
    if msg == WM_DESTROY {
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// 启动后台零开销显示器电源监听线程（幂等，进程生命周期内仅启动一次）
pub fn start_display_power_monitor() {
    if MONITOR_STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("gpui-power-monitor".to_string())
        .spawn(|| unsafe {
            let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
            let class_name = w!("Tools3000GpuiPowerMonitor");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(power_wnd_proc),
                hInstance: hinst,
                lpszClassName: class_name,
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);
            let Ok(hwnd) = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class_name,
                w!("Tools3000GpuiPowerMonitor"),
                WINDOW_STYLE::default(),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(hinst),
                None,
            ) else {
                return;
            };
            if hwnd.0.is_null() {
                return;
            }
            let notify = RegisterPowerSettingNotification(
                HANDLE(hwnd.0),
                &GUID_CONSOLE_DISPLAY_STATE as *const GUID,
                DEVICE_NOTIFY_WINDOW_HANDLE,
            )
            .ok();
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, Some(hwnd), 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if let Some(h) = notify {
                let _ = UnregisterPowerSettingNotification(h);
            }
            let _ = DestroyWindow(hwnd);
        });
}

#[cfg(test)]
pub(crate) fn test_power_state_guard() -> std::sync::MutexGuard<'static, ()> {
    static TEST_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    TEST_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
pub(crate) fn reset_power_state_for_tests() {
    DISPLAY_POWER_OFF.store(false, Ordering::Release);
    if let Ok(mut slot) = transition_slot().lock() {
        *slot = None;
    }
    if let Ok(mut g) = suspended_titles_slot().lock() {
        g.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn console_display_state_classifies_off_only_for_zero() {
        assert!(classify_console_display_state(0));
        assert!(!classify_console_display_state(1));
        assert!(!classify_console_display_state(2));
    }

    #[test]
    fn display_power_transition_is_edge_triggered() {
        let _guard = test_power_state_guard();
        reset_power_state_for_tests();

        apply_display_power_state(false, &[]);
        assert_eq!(take_display_power_transition(), None);

        apply_display_power_state(true, &[]);
        assert!(is_display_power_off());
        assert_eq!(take_display_power_transition(), Some(true));
        // 重复通知不产生重复边沿
        apply_display_power_state(true, &[]);
        assert_eq!(take_display_power_transition(), None);

        apply_display_power_state(false, &[]);
        assert!(!is_display_power_off());
        assert_eq!(take_display_power_transition(), Some(false));
    }

    #[test]
    fn display_off_records_title_before_hide_rolls_back_on_failure_and_sets_flag_last() {
        let _guard = test_power_state_guard();
        reset_power_state_for_tests();

        let managed = &["WinA", "WinB", "WinHidden"];
        let mut hide_calls = Vec::new();
        apply_display_power_state_with(
            true,
            managed,
            |title| title == "WinA" || title == "WinB",
            |title| {
                // 在 hide 执行瞬间：标题必须已入表，且 DISPLAY_POWER_OFF 尚未置 true（消除 TOCTOU）
                assert!(
                    is_title_suspended_for_display_off(title),
                    "hide_window({title}) 执行前标题必须已写入 SUSPENDED_TITLES"
                );
                assert!(
                    !is_display_power_off(),
                    "hide_window({title}) 完成前 DISPLAY_POWER_OFF 绝不能提前为 true"
                );
                hide_calls.push(title);
                // 模拟 WinB 隐藏失败，仅 WinA 成功
                title == "WinA"
            },
            || unreachable!("息屏不应调用 restore"),
        );

        assert_eq!(hide_calls, vec!["WinA", "WinB"]);
        assert!(is_display_power_off());
        assert!(is_title_suspended_for_display_off("WinA"));
        assert!(
            !is_title_suspended_for_display_off("WinB"),
            "隐藏失败的 WinB 必须从 SUSPENDED_TITLES 回滚"
        );
        assert!(!is_title_suspended_for_display_off("WinHidden"));
        assert!(has_suspended_visible_windows());

        // 亮屏边沿：先撤销 DISPLAY_POWER_OFF 再调用 restore，且唤醒后清除挂起记录
        let mut restored = false;
        apply_display_power_state_with(
            false,
            managed,
            |_| false,
            |_| false,
            || {
                assert!(
                    !is_display_power_off(),
                    "restore 执行前 DISPLAY_POWER_OFF 必须已复位为 false"
                );
                if let Ok(mut g) = suspended_titles_slot().lock() {
                    g.clear();
                }
                restored = true;
            },
        );
        assert!(restored);
        assert!(!is_title_suspended_for_display_off("WinA"));
        assert!(!has_suspended_visible_windows());
    }
}
