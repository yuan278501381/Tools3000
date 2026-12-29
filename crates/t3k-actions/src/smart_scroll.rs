//! `SmartScrollController` 跨应用三层智能滚顶 / 滚底策略与 Win32 原生执行引擎（含 `#189` 浏览器地址栏焦点避让）。
//!
//! 1:1 对齐 `main:src/core/commands/SmartScrollController.cpp`：
//! - Layer 1: UIA `ScrollPattern`（`CUIAutomation8` 回退 `CUIAutomation`，40ms 连接 / 60ms 事务超时护栏，
//!   跳过单行 `Edit` 向上攀爬至多 24 层，实测滚动百分比位移确认到达极限边界）；
//! - Layer 2: Win32 原生 `WS_VSCROLL` + `SendMessageTimeoutW(WM_VSCROLL, SB_TOP/SB_BOTTOM, 60ms)` + `GetScrollInfo` 位移校验；
//! - Layer 3: 分应用键盘路由策略 + `#189` 浏览器地址栏焦点避让 24 步 `WM_MOUSEWHEEL` 脉冲。

use serde::{Deserialize, Serialize};

use crate::builtin_bus::is_system_desktop_or_shell_class_name;
use crate::constants::{
    BROWSER_WHEEL_PULSE_DETENT, BROWSER_WHEEL_PULSE_STEPS, TAG_INTERNAL_KB_EXTRA_INFO,
};

/// 分应用键盘兜底路由策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScrollTargetStrategy {
    /// Word / WPS / Excel / PDF / 代码编辑器 -> `Ctrl+Home` / `Ctrl+End`
    DocumentCtrlHome,
    /// PowerPoint / WPS 演示 -> `Home` / `End`
    PresentationHome,
    /// 浏览器：PDF 视图或可编辑框用 `Ctrl+Home/End`，普通网页用 `Home/End`（光标在网页区且焦点在地址栏时改走滚轮脉冲）
    BrowserSmart,
    /// 通用桌面列表与音乐播放器 -> `Home` / `End`
    GeneralHome,
}

/// 智能滚顶/滚底三层探针输入快照（支持实机与 100% 离线确定性测试）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SmartScrollProbe {
    pub exe_name: String,
    pub class_name: String,
    pub window_title: String,
    pub to_top: bool,
    pub prefer_foreground_window: bool,
    pub uia_scroll_succeeded: bool,
    pub win32_vscroll_succeeded: bool,
    pub focus_is_editable_text: bool,
    pub focus_in_browser_chrome: bool,
    pub cursor_over_web_content: bool,
}

/// 三层智能滚动裁决输出动作。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "layer", rename_all = "snake_case")]
pub enum SmartScrollAction {
    BlockedSystemShell,
    UiaScrollPattern,
    Win32NativeVScroll,
    BrowserWheelPulse {
        steps: u32,
        detent: i16,
    },
    KeyCombo {
        use_ctrl: bool,
        virtual_key: &'static str,
        strategy: ScrollTargetStrategy,
    },
}

/// 纯策略分类器：依据小写进程名、窗口类名与标题判定键盘兜底策略。
pub fn classify_scroll_target_strategy(
    exe_lower: &str,
    class_lower: &str,
    title_lower: &str,
) -> ScrollTargetStrategy {
    if matches!(exe_lower, "powerpnt.exe" | "wpp.exe") || class_lower.contains("pptframeclass") {
        return ScrollTargetStrategy::PresentationHome;
    }

    if matches!(
        exe_lower,
        "chrome.exe"
            | "msedge.exe"
            | "firefox.exe"
            | "brave.exe"
            | "vivaldi.exe"
            | "opera.exe"
            | "arc.exe"
            | "waterfox.exe"
            | "floorp.exe"
            | "centbrowser.exe"
            | "360chrome.exe"
            | "360chromex.exe"
            | "qqbrowser.exe"
            | "sogouexplorer.exe"
            | "quark.exe"
            | "zen.exe"
    ) {
        if title_lower.contains(".pdf")
            || title_lower.contains("pdf -")
            || title_lower.contains("pdf \u{2014}")
        {
            return ScrollTargetStrategy::DocumentCtrlHome;
        }
        return ScrollTargetStrategy::BrowserSmart;
    }

    if matches!(
        exe_lower,
        "winword.exe"
            | "wps.exe"
            | "excel.exe"
            | "et.exe"
            | "acrobat.exe"
            | "acrord32.exe"
            | "foxitpdfreader.exe"
            | "foxitreader.exe"
            | "foxitpdfeditor.exe"
            | "sumatrapdf.exe"
            | "pdfxcview.exe"
            | "pdfxedit.exe"
            | "cajvieweru.exe"
            | "okular.exe"
            | "code.exe"
            | "code - insiders.exe"
            | "cursor.exe"
            | "windsurf.exe"
            | "devenv.exe"
            | "idea64.exe"
            | "clion64.exe"
            | "pycharm64.exe"
            | "webstorm64.exe"
            | "goland64.exe"
            | "rider64.exe"
            | "notepad.exe"
            | "notepad++.exe"
            | "sublime_text.exe"
            | "obsidian.exe"
            | "typora.exe"
            | "onenote.exe"
            | "wordpad.exe"
            | "soffice.bin"
    ) || class_lower.contains("opusapp")
        || class_lower.contains("xlmain")
        || class_lower.contains("acrobat")
        || class_lower.contains("scintilla")
    {
        return ScrollTargetStrategy::DocumentCtrlHome;
    }

    ScrollTargetStrategy::GeneralHome
}

/// `#189` 浏览器地址栏/标签栏焦点避让判定：
/// 鼠标手势落在网页渲染区但焦点卡在地址栏时，改走零焦点破坏的高跨度 `WM_MOUSEWHEEL` 脉冲。
pub const fn should_use_browser_wheel_pulse_fallback(
    strategy: ScrollTargetStrategy,
    prefer_foreground_window: bool,
    focus_in_browser_chrome: bool,
    cursor_over_web_content: bool,
) -> bool {
    matches!(strategy, ScrollTargetStrategy::BrowserSmart)
        && !prefer_foreground_window
        && focus_in_browser_chrome
        && cursor_over_web_content
}

/// 三层智能滚动策略与执行控制器。
#[derive(Debug, Default)]
pub struct SmartScrollController;

impl SmartScrollController {
    pub fn new() -> Self {
        Self
    }

    /// 根据三层探针结果裁决最终滚动执行动作（纯函数，100% 确定性可单测）。
    pub fn decide(&self, probe: &SmartScrollProbe) -> SmartScrollAction {
        if is_system_desktop_or_shell_class_name(&probe.class_name) {
            return SmartScrollAction::BlockedSystemShell;
        }
        if probe.uia_scroll_succeeded {
            return SmartScrollAction::UiaScrollPattern;
        }
        if probe.win32_vscroll_succeeded {
            return SmartScrollAction::Win32NativeVScroll;
        }

        let exe_low = probe
            .exe_name
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or(&probe.exe_name)
            .to_ascii_lowercase();
        let class_low = probe.class_name.to_ascii_lowercase();
        let title_low = probe.window_title.to_ascii_lowercase();

        let strategy = classify_scroll_target_strategy(&exe_low, &class_low, &title_low);
        if should_use_browser_wheel_pulse_fallback(
            strategy,
            probe.prefer_foreground_window,
            probe.focus_in_browser_chrome,
            probe.cursor_over_web_content,
        ) {
            let detent = if probe.to_top {
                BROWSER_WHEEL_PULSE_DETENT
            } else {
                -BROWSER_WHEEL_PULSE_DETENT
            };
            return SmartScrollAction::BrowserWheelPulse {
                steps: BROWSER_WHEEL_PULSE_STEPS,
                detent,
            };
        }

        let use_ctrl = matches!(strategy, ScrollTargetStrategy::DocumentCtrlHome)
            || (matches!(strategy, ScrollTargetStrategy::BrowserSmart)
                && probe.focus_is_editable_text);
        SmartScrollAction::KeyCombo {
            use_ctrl,
            virtual_key: if probe.to_top { "VK_HOME" } else { "VK_END" },
            strategy,
        }
    }

    /// 实机执行三层智能滚顶 / 滚底（Layer1 UIA -> Layer2 WM_VSCROLL -> Layer3 分应用策略 + #189 脉冲）。
    pub fn execute_to_edge(
        &self,
        target_window_hwnd: isize,
        to_top: bool,
        prefer_foreground_window: bool,
    ) -> SmartScrollAction {
        execute_smart_scroll_to_edge(target_window_hwnd, to_top, prefer_foreground_window)
    }
}

/// 顶层便捷入口：实机执行三层智能滚顶 / 滚底（1:1 复刻 `main:executeSmartScrollToEdge`）。
pub fn execute_smart_scroll_to_edge(
    target_window_hwnd: isize,
    to_top: bool,
    prefer_foreground_window: bool,
) -> SmartScrollAction {
    #[cfg(windows)]
    {
        win_smart_scroll::execute_smart_scroll_to_edge_win32(
            target_window_hwnd,
            to_top,
            prefer_foreground_window,
        )
    }
    #[cfg(not(windows))]
    {
        let _ = (target_window_hwnd, to_top, prefer_foreground_window);
        SmartScrollAction::BlockedSystemShell
    }
}

#[cfg(windows)]
mod win_smart_scroll {
    use std::ffi::c_void;
    use std::ptr::null_mut;
    use std::time::Duration;

    use t3k_logging::t3k_debug;
    use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP,
        MAPVK_VK_TO_VSC, MapVirtualKeyW, SendInput, VIRTUAL_KEY,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GA_ROOT, GWL_STYLE, GetAncestor, GetClassNameW, GetClientRect, GetCursorPos,
        GetForegroundWindow, GetParent, GetScrollInfo, GetWindowLongPtrW, GetWindowTextW,
        GetWindowThreadProcessId, IsWindow, PostMessageW, SB_BOTTOM, SB_TOP, SB_VERT, SCROLLINFO,
        SIF_ALL, SIF_POS, SMTO_ABORTIFHUNG, SMTO_NORMAL, SendMessageTimeoutW, SetForegroundWindow,
        WM_MOUSEWHEEL, WM_VSCROLL, WS_VSCROLL, WindowFromPoint,
    };
    use windows::core::{BOOL, GUID, HRESULT};

    use super::*;

    const COINIT_APARTMENTTHREADED_FLAG: u32 = 0x2;
    const COINIT_DISABLE_OLE1DDE_FLAG: u32 = 0x4;
    const COINIT_MULTITHREADED_FLAG: u32 = 0x0;
    const RPC_E_CHANGED_MODE_HR: i32 = -2147417850_i32; // 0x80010106
    const CLSCTX_INPROC_SERVER_U32: u32 = 0x1;

    const CLSID_CUIAUTOMATION8: GUID = GUID::from_u128(0xe22ad333_b25f_460c_83d0_0581107395c9);
    const CLSID_CUIAUTOMATION: GUID = GUID::from_u128(0xff48dba4_60ef_4201_aa87_54103eef594e);
    const IID_IUIAUTOMATION: GUID = GUID::from_u128(0x30cbe57d_d9d0_452a_ab13_7ac5ac4825ee);
    const IID_IUIAUTOMATION2: GUID = GUID::from_u128(0x34723aff_0c9d_49d0_9896_7ab52df8cd8a);
    const IID_IUIAUTOMATION_SCROLL_PATTERN: GUID =
        GUID::from_u128(0x88f4d42a_e881_459d_a77c_73bbbb7e02dc);
    const IID_IUIAUTOMATION_VALUE_PATTERN: GUID =
        GUID::from_u128(0xa94cd8b1_0844_4cd6_9d2d_640537ab39e9);

    const UIA_VALUE_PATTERN_ID: i32 = 10002;
    const UIA_SCROLL_PATTERN_ID: i32 = 10004;
    const UIA_SCROLL_PATTERN_NO_SCROLL: f64 = -1.0;

    const UIA_BUTTON_CTRL: i32 = 50000;
    const UIA_EDIT_CTRL: i32 = 50004;
    const UIA_MENU_ITEM_CTRL: i32 = 50011;
    const UIA_TAB_ITEM_CTRL: i32 = 50019;
    const UIA_TOOLBAR_CTRL: i32 = 50021;

    const PROCESS_QUERY_LIMITED_INFORMATION_FLAG: u32 = 0x1000;

    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoInitializeEx(pv_reserved: *mut c_void, dw_co_init: u32) -> HRESULT;
        fn CoUninitialize();
        fn CoCreateInstance(
            rclsid: *const GUID,
            punk_outer: *mut c_void,
            dw_cls_context: u32,
            riid: *const GUID,
            ppv: *mut *mut c_void,
        ) -> HRESULT;
    }

    #[link(name = "oleaut32")]
    unsafe extern "system" {
        fn SysStringLen(bstr: *const u16) -> u32;
        fn SysFreeString(bstr: *mut u16);
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn ScreenToClient(hwnd: *mut c_void, lp_point: *mut POINT) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(
            dw_desired_access: u32,
            b_inherit_handle: i32,
            dw_process_id: u32,
        ) -> *mut c_void;
        fn QueryFullProcessImageNameW(
            h_process: *mut c_void,
            dw_flags: u32,
            lp_exe_name: *mut u16,
            lpdw_size: *mut u32,
        ) -> i32;
        fn CloseHandle(h_object: *mut c_void) -> i32;
    }

    #[repr(C)]
    struct ComRaw {
        vtbl: *const *const c_void,
    }

    struct RawComPtr(*mut c_void);

    impl RawComPtr {
        fn new(ptr: *mut c_void) -> Option<Self> {
            if ptr.is_null() {
                None
            } else {
                Some(Self(ptr))
            }
        }

        fn as_ptr(&self) -> *mut c_void {
            self.0
        }

        unsafe fn vtbl_slot(&self, idx: usize) -> *const c_void {
            let vtbl = unsafe { (*(self.0 as *const ComRaw)).vtbl };
            unsafe { *vtbl.add(idx) }
        }

        unsafe fn query_interface(&self, iid: &GUID) -> Option<Self> {
            let qi: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT =
                unsafe { std::mem::transmute(self.vtbl_slot(0)) };
            let mut out = null_mut();
            let hr = unsafe { qi(self.0, iid as *const GUID, &mut out) };
            if hr.is_ok() { Self::new(out) } else { None }
        }

        fn clone_ref(&self) -> Self {
            unsafe {
                let add_ref: unsafe extern "system" fn(*mut c_void) -> u32 =
                    std::mem::transmute(self.vtbl_slot(1));
                add_ref(self.0);
            }
            Self(self.0)
        }
    }

    impl Drop for RawComPtr {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let release: unsafe extern "system" fn(*mut c_void) -> u32 =
                        std::mem::transmute(self.vtbl_slot(2));
                    release(self.0);
                }
                self.0 = null_mut();
            }
        }
    }

    struct ScopedComInit {
        initialized: bool,
    }

    impl ScopedComInit {
        fn enter() -> Self {
            let mut hr = unsafe {
                CoInitializeEx(
                    null_mut(),
                    COINIT_APARTMENTTHREADED_FLAG | COINIT_DISABLE_OLE1DDE_FLAG,
                )
            };
            if hr.0 == RPC_E_CHANGED_MODE_HR {
                hr = unsafe { CoInitializeEx(null_mut(), COINIT_MULTITHREADED_FLAG) };
            }
            Self {
                initialized: hr.is_ok(),
            }
        }
    }

    impl Drop for ScopedComInit {
        fn drop(&mut self) {
            if self.initialized {
                unsafe { CoUninitialize() };
            }
        }
    }

    fn create_safe_ui_automation() -> Option<RawComPtr> {
        let mut raw = null_mut();
        let mut hr = unsafe {
            CoCreateInstance(
                &CLSID_CUIAUTOMATION8,
                null_mut(),
                CLSCTX_INPROC_SERVER_U32,
                &IID_IUIAUTOMATION,
                &mut raw,
            )
        };
        if hr.is_err() || raw.is_null() {
            raw = null_mut();
            hr = unsafe {
                CoCreateInstance(
                    &CLSID_CUIAUTOMATION,
                    null_mut(),
                    CLSCTX_INPROC_SERVER_U32,
                    &IID_IUIAUTOMATION,
                    &mut raw,
                )
            };
        }
        if hr.is_err() || raw.is_null() {
            return None;
        }
        let uia = RawComPtr::new(raw)?;
        // IUIAutomation2: SetConnectionTimeout = slot 61 (40ms), SetTransactionTimeout = slot 63 (60ms)
        if let Some(uia2) = unsafe { uia.query_interface(&IID_IUIAUTOMATION2) } {
            unsafe {
                let set_conn: unsafe extern "system" fn(*mut c_void, u32) -> HRESULT =
                    std::mem::transmute(uia2.vtbl_slot(61));
                let set_tx: unsafe extern "system" fn(*mut c_void, u32) -> HRESULT =
                    std::mem::transmute(uia2.vtbl_slot(63));
                let _ = set_conn(uia2.as_ptr(), 40);
                let _ = set_tx(uia2.as_ptr(), 60);
            }
        }
        Some(uia)
    }

    fn get_window_class_name(hwnd: HWND) -> String {
        if hwnd.0.is_null() {
            return String::new();
        }
        let mut buf = [0u16; 128];
        let len = unsafe { GetClassNameW(hwnd, &mut buf) };
        if len > 0 {
            String::from_utf16_lossy(&buf[..len as usize])
        } else {
            String::new()
        }
    }

    fn get_window_title(hwnd: HWND) -> String {
        if hwnd.0.is_null() {
            return String::new();
        }
        let mut buf = [0u16; 256];
        let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
        if len > 0 {
            String::from_utf16_lossy(&buf[..len as usize])
        } else {
            String::new()
        }
    }

    fn get_process_exe_lower(hwnd: HWND) -> String {
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        if pid == 0 {
            return String::new();
        }
        let h_proc = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION_FLAG, 0, pid) };
        if h_proc.is_null() {
            return String::new();
        }
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = unsafe { QueryFullProcessImageNameW(h_proc, 0, buf.as_mut_ptr(), &mut len) };
        unsafe {
            CloseHandle(h_proc);
        }
        if ok == 0 || len == 0 {
            return String::new();
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        full.rsplit(['\\', '/'])
            .next()
            .unwrap_or(&full)
            .to_ascii_lowercase()
    }

    fn is_protected_shell_window(hwnd: HWND) -> bool {
        if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
            return true;
        }
        let root = {
            let r = unsafe { GetAncestor(hwnd, GA_ROOT) };
            if !r.0.is_null() { r } else { hwnd }
        };
        let cls = get_window_class_name(root);
        // 放行 UWP CoreWindow，严守其余系统外壳与桌面保护
        if cls == "Windows.UI.Core.CoreWindow" {
            return false;
        }
        is_system_desktop_or_shell_class_name(&cls)
    }

    fn is_element_owned_by_root(el: &RawComPtr, target_root: HWND) -> bool {
        // IUIAutomationElement::CurrentNativeWindowHandle = slot 36
        let mut raw_hwnd = HWND(null_mut());
        let hr_hwnd = unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *mut HWND) -> HRESULT =
                std::mem::transmute(el.vtbl_slot(36));
            f(el.as_ptr(), &mut raw_hwnd)
        };
        if hr_hwnd.is_ok() && !raw_hwnd.0.is_null() {
            let root = unsafe { GetAncestor(raw_hwnd, GA_ROOT) };
            let eff = if !root.0.is_null() { root } else { raw_hwnd };
            return eff == target_root;
        }
        // 无句柄 DOM/WPF/Electron 节点回退 PID 归属校验（CurrentProcessId = slot 20）
        let mut el_pid: i32 = 0;
        let mut target_pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(target_root, Some(&mut target_pid));
        }
        if target_pid != 0 {
            let hr_pid = unsafe {
                let f: unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT =
                    std::mem::transmute(el.vtbl_slot(20));
                f(el.as_ptr(), &mut el_pid)
            };
            if hr_pid.is_ok() && el_pid > 0 {
                return el_pid as u32 == target_pid;
            }
        }
        true
    }

    fn el_control_type(el: &RawComPtr) -> Option<i32> {
        // CurrentControlType = slot 21
        let mut ctrl_type = 0i32;
        let hr = unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT =
                std::mem::transmute(el.vtbl_slot(21));
            f(el.as_ptr(), &mut ctrl_type)
        };
        hr.is_ok().then_some(ctrl_type)
    }

    fn el_native_hwnd(el: &RawComPtr) -> Option<HWND> {
        // CurrentNativeWindowHandle = slot 36
        let mut h = HWND(null_mut());
        let hr = unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *mut HWND) -> HRESULT =
                std::mem::transmute(el.vtbl_slot(36));
            f(el.as_ptr(), &mut h)
        };
        if hr.is_ok() && !h.0.is_null() {
            Some(h)
        } else {
            None
        }
    }

    fn el_class_name(el: &RawComPtr) -> Option<String> {
        // CurrentClassName = slot 30
        let mut bstr: *mut u16 = null_mut();
        let hr = unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> HRESULT =
                std::mem::transmute(el.vtbl_slot(30));
            f(el.as_ptr(), &mut bstr)
        };
        if hr.is_err() || bstr.is_null() {
            return None;
        }
        let len = unsafe { SysStringLen(bstr) } as usize;
        let out = unsafe { String::from_utf16_lossy(std::slice::from_raw_parts(bstr, len)) };
        unsafe { SysFreeString(bstr) };
        Some(out)
    }

    fn el_get_pattern(el: &RawComPtr, pattern_id: i32, iid: &GUID) -> Option<RawComPtr> {
        // GetCurrentPatternAs = slot 14
        let mut out = null_mut();
        let hr = unsafe {
            let f: unsafe extern "system" fn(
                *mut c_void,
                i32,
                *const GUID,
                *mut *mut c_void,
            ) -> HRESULT = std::mem::transmute(el.vtbl_slot(14));
            f(el.as_ptr(), pattern_id, iid as *const GUID, &mut out)
        };
        if hr.is_ok() { RawComPtr::new(out) } else { None }
    }

    #[derive(Default)]
    struct UiaProbeResult {
        scrolled: bool,
        focus_is_editable_text: bool,
        focus_in_browser_chrome: bool,
    }

    fn try_uia_scroll_to_edge(
        target_root: HWND,
        to_top: bool,
        prefer_foreground_window: bool,
    ) -> UiaProbeResult {
        let mut res = UiaProbeResult::default();
        if target_root.0.is_null() || !unsafe { IsWindow(Some(target_root)) }.as_bool() {
            return res;
        }
        let _com = ScopedComInit::enter();
        let Some(uia) = create_safe_ui_automation() else {
            return res;
        };

        // 1. 探测当前焦点控件是否为可编辑文本或浏览器顶栏壳层（地址栏/标签栏/工具栏）
        let mut focused_raw = null_mut();
        let hr_focus = unsafe {
            // IUIAutomation::GetFocusedElement = slot 8
            let f: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT =
                std::mem::transmute(uia.vtbl_slot(8));
            f(uia.as_ptr(), &mut focused_raw)
        };
        let focused_el = if hr_focus.is_ok() {
            RawComPtr::new(focused_raw)
        } else {
            None
        };

        if let Some(ref f_el) = focused_el
            && is_element_owned_by_root(f_el, target_root)
            && let Some(ctrl_type) = el_control_type(f_el)
        {
            if ctrl_type == UIA_EDIT_CTRL {
                let mut is_ro = BOOL(0);
                if let Some(val_pat) = el_get_pattern(
                    f_el,
                    UIA_VALUE_PATTERN_ID,
                    &IID_IUIAUTOMATION_VALUE_PATTERN,
                ) {
                    // IUIAutomationValuePattern::CurrentIsReadOnly = slot 5
                    let _ = unsafe {
                        let f: unsafe extern "system" fn(*mut c_void, *mut BOOL) -> HRESULT =
                            std::mem::transmute(val_pat.vtbl_slot(5));
                        f(val_pat.as_ptr(), &mut is_ro)
                    };
                }
                if !is_ro.as_bool() {
                    res.focus_is_editable_text = true;
                }
            }
            if matches!(
                ctrl_type,
                UIA_EDIT_CTRL
                    | UIA_TAB_ITEM_CTRL
                    | UIA_TOOLBAR_CTRL
                    | UIA_BUTTON_CTRL
                    | UIA_MENU_ITEM_CTRL
            ) {
                let same_as_root = el_native_hwnd(f_el) == Some(target_root);
                let is_chrome_ui = el_class_name(f_el).is_some_and(|c| {
                    c.contains("Omnibox")
                        || c.contains("LocationBar")
                        || c.contains("Toolbar")
                        || c.contains("Tab")
                });
                if same_as_root || is_chrome_ui {
                    res.focus_in_browser_chrome = true;
                }
            }
        }

        // 2. 确定攀爬起点：光标下元素 -> 焦点元素 -> 窗口根元素
        let mut start_el: Option<RawComPtr> = None;
        if !prefer_foreground_window {
            let mut pt = POINT::default();
            if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                let mut pt_raw = null_mut();
                // IUIAutomation::ElementFromPoint = slot 7
                let hr = unsafe {
                    let f: unsafe extern "system" fn(*mut c_void, POINT, *mut *mut c_void) -> HRESULT =
                        std::mem::transmute(uia.vtbl_slot(7));
                    f(uia.as_ptr(), pt, &mut pt_raw)
                };
                if hr.is_ok() {
                    start_el = RawComPtr::new(pt_raw);
                }
            }
        }
        if start_el.is_none() {
            start_el = focused_el.as_ref().map(RawComPtr::clone_ref);
        }
        if start_el.is_none() {
            let mut h_raw = null_mut();
            // IUIAutomation::ElementFromHandle = slot 6
            let hr = unsafe {
                let f: unsafe extern "system" fn(*mut c_void, HWND, *mut *mut c_void) -> HRESULT =
                    std::mem::transmute(uia.vtbl_slot(6));
                f(uia.as_ptr(), target_root, &mut h_raw)
            };
            if hr.is_ok() {
                start_el = RawComPtr::new(h_raw);
            }
        }
        let Some(mut cur) = start_el else {
            return res;
        };

        // IUIAutomation::RawViewWalker = slot 16
        let mut walker_raw = null_mut();
        let hr_w = unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT =
                std::mem::transmute(uia.vtbl_slot(16));
            f(uia.as_ptr(), &mut walker_raw)
        };
        let Some(walker) = (if hr_w.is_ok() {
            RawComPtr::new(walker_raw)
        } else {
            None
        }) else {
            return res;
        };

        for _depth in 0..24 {
            if !is_element_owned_by_root(&cur, target_root) {
                break;
            }
            let skip_edit = el_control_type(&cur) == Some(UIA_EDIT_CTRL);
            if !skip_edit
                && let Some(scroll_pat) = el_get_pattern(
                    &cur,
                    UIA_SCROLL_PATTERN_ID,
                    &IID_IUIAUTOMATION_SCROLL_PATTERN,
                )
            {
                let mut v_scrollable = BOOL(0);
                // CurrentVerticallyScrollable = slot 10
                let hr_vs = unsafe {
                    let f: unsafe extern "system" fn(*mut c_void, *mut BOOL) -> HRESULT =
                        std::mem::transmute(scroll_pat.vtbl_slot(10));
                    f(scroll_pat.as_ptr(), &mut v_scrollable)
                };
                if hr_vs.is_ok() && v_scrollable.as_bool() {
                    let mut view_size = 100.0f64;
                    let mut before_pct = -1.0f64;
                    unsafe {
                        // CurrentVerticalViewSize = slot 8, CurrentVerticalScrollPercent = slot 6
                        let f_vs: unsafe extern "system" fn(*mut c_void, *mut f64) -> HRESULT =
                            std::mem::transmute(scroll_pat.vtbl_slot(8));
                        let f_vp: unsafe extern "system" fn(*mut c_void, *mut f64) -> HRESULT =
                            std::mem::transmute(scroll_pat.vtbl_slot(6));
                        let _ = f_vs(scroll_pat.as_ptr(), &mut view_size);
                        let _ = f_vp(scroll_pat.as_ptr(), &mut before_pct);
                    }
                    if view_size < 99.5 && before_pct >= 0.0 {
                        let target_pct = if to_top { 0.0 } else { 100.0 };
                        let already_at_edge = if to_top {
                            before_pct <= 1.0
                        } else {
                            before_pct >= 99.0
                        };
                        if !already_at_edge {
                            // SetScrollPercent = slot 4
                            let set_hr = unsafe {
                                let f_set: unsafe extern "system" fn(*mut c_void, f64, f64) -> HRESULT =
                                    std::mem::transmute(scroll_pat.vtbl_slot(4));
                                f_set(scroll_pat.as_ptr(), UIA_SCROLL_PATTERN_NO_SCROLL, target_pct)
                            };
                            if set_hr.is_ok() {
                                let mut after_pct = before_pct;
                                unsafe {
                                    let f_vp: unsafe extern "system" fn(*mut c_void, *mut f64) -> HRESULT =
                                        std::mem::transmute(scroll_pat.vtbl_slot(6));
                                    let _ = f_vp(scroll_pat.as_ptr(), &mut after_pct);
                                }
                                let reached = if to_top {
                                    after_pct <= 3.0
                                } else {
                                    after_pct >= 97.0
                                };
                                let moved = (after_pct - before_pct).abs() >= 1.0;
                                if reached && moved {
                                    res.scrolled = true;
                                    return res;
                                }
                            }
                        }
                    }
                }
            }

            // IUIAutomationTreeWalker::GetParentElement = slot 3
            let mut parent_raw = null_mut();
            let hr_p = unsafe {
                let f: unsafe extern "system" fn(
                    *mut c_void,
                    *mut c_void,
                    *mut *mut c_void,
                ) -> HRESULT = std::mem::transmute(walker.vtbl_slot(3));
                f(walker.as_ptr(), cur.as_ptr(), &mut parent_raw)
            };
            let Some(parent) = (if hr_p.is_ok() {
                RawComPtr::new(parent_raw)
            } else {
                None
            }) else {
                break;
            };
            cur = parent;
        }

        res
    }

    fn is_chromium_render_child_window(hwnd: HWND) -> bool {
        if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
            return false;
        }
        let cls = get_window_class_name(hwnd);
        matches!(
            cls.as_str(),
            "Chrome_RenderWidgetHostHWND"
                | "Intermediate D3D Window"
                | "MozillaCompositorWindowClass"
        )
    }

    fn try_win32_native_vscroll(
        target_root: HWND,
        to_top: bool,
        prefer_foreground_window: bool,
    ) -> bool {
        if target_root.0.is_null() || !unsafe { IsWindow(Some(target_root)) }.as_bool() {
            return false;
        }

        let mut candidate = HWND(null_mut());
        if !prefer_foreground_window {
            let mut pt = POINT::default();
            if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                let under = unsafe { WindowFromPoint(pt) };
                if !under.0.is_null() && unsafe { IsWindow(Some(under)) }.as_bool() {
                    let root = unsafe { GetAncestor(under, GA_ROOT) };
                    let eff = if !root.0.is_null() { root } else { under };
                    if eff == target_root {
                        candidate = under;
                    }
                }
            }
        }
        if candidate.0.is_null() {
            candidate = target_root;
        }

        for _depth in 0..8 {
            if candidate.0.is_null() || !unsafe { IsWindow(Some(candidate)) }.as_bool() {
                break;
            }
            if is_chromium_render_child_window(candidate) {
                return false;
            }
            let style = unsafe { GetWindowLongPtrW(candidate, GWL_STYLE) } as u32;
            if (style & WS_VSCROLL.0) != 0 {
                let mut si = SCROLLINFO {
                    cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
                    fMask: SIF_ALL,
                    ..Default::default()
                };
                if unsafe { GetScrollInfo(candidate, SB_VERT, &mut si) }.is_ok() && si.nMax > si.nMin
                {
                    let max_eff = si
                        .nMin
                        .max(si.nMax - (si.nPage.max(1) as i32) + 1);
                    let already_at_edge = if to_top {
                        si.nPos <= si.nMin
                    } else {
                        si.nPos >= max_eff
                    };
                    if !already_at_edge {
                        let mut msg_res = 0usize;
                        let sb_cmd = if to_top { SB_TOP.0 } else { SB_BOTTOM.0 } as usize;
                        let sent = unsafe {
                            SendMessageTimeoutW(
                                candidate,
                                WM_VSCROLL,
                                WPARAM(sb_cmd),
                                LPARAM(0),
                                SMTO_ABORTIFHUNG | SMTO_NORMAL,
                                60,
                                Some(&mut msg_res),
                            )
                        };
                        if sent.0 != 0 {
                            let mut after = SCROLLINFO {
                                cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
                                fMask: SIF_POS,
                                ..Default::default()
                            };
                            if unsafe { GetScrollInfo(candidate, SB_VERT, &mut after) }.is_ok()
                                && after.nPos != si.nPos
                            {
                                return true;
                            }
                        }
                    }
                }
            }

            if candidate == target_root {
                break;
            }
            let Ok(parent) = (unsafe { GetParent(candidate) }) else {
                break;
            };
            candidate = parent;
        }
        false
    }

    fn find_cursor_browser_render_target(target_root: HWND) -> Option<(HWND, POINT)> {
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_err() {
            return None;
        }
        let under = unsafe { WindowFromPoint(pt) };
        if under.0.is_null() || !unsafe { IsWindow(Some(under)) }.as_bool() {
            return None;
        }
        let root = unsafe { GetAncestor(under, GA_ROOT) };
        let eff = if !root.0.is_null() { root } else { under };
        if eff != target_root {
            return None;
        }
        if is_chromium_render_child_window(under) {
            return Some((under, pt));
        }
        let mut client_rc = RECT::default();
        if unsafe { GetClientRect(target_root, &mut client_rc) }.is_ok() {
            let mut client_pt = pt;
            if unsafe { ScreenToClient(target_root.0, &mut client_pt) } != 0
                && client_pt.x >= client_rc.left
                && client_pt.x < client_rc.right
                && client_pt.y >= client_rc.top + 80
                && client_pt.y < client_rc.bottom
            {
                return Some((under, pt));
            }
        }
        None
    }

    fn send_browser_wheel_pulse_to_edge(wheel_target: HWND, screen_pt: POINT, to_top: bool) {
        if wheel_target.0.is_null() || !unsafe { IsWindow(Some(wheel_target)) }.as_bool() {
            return;
        }
        let signed_delta: i16 = if to_top {
            BROWSER_WHEEL_PULSE_DETENT
        } else {
            -BROWSER_WHEEL_PULSE_DETENT
        };
        let wp = WPARAM(((signed_delta as u16) as usize) << 16);
        let lo = (screen_pt.x as i16 as u16) as u32;
        let hi = (screen_pt.y as i16 as u16) as u32;
        let lp = LPARAM((lo | (hi << 16)) as i32 as isize);
        for _ in 0..BROWSER_WHEEL_PULSE_STEPS {
            let _ = unsafe { PostMessageW(Some(wheel_target), WM_MOUSEWHEEL, wp, lp) };
        }
    }

    fn make_key_input(vk: u16, is_up: bool, extended: bool) -> INPUT {
        let scan = unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) } as u16;
        let mut flags = windows::Win32::UI::Input::KeyboardAndMouse::KEYBD_EVENT_FLAGS(0);
        if is_up {
            flags |= KEYEVENTF_KEYUP;
        }
        if extended {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(vk),
                    wScan: scan,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: TAG_INTERNAL_KB_EXTRA_INFO,
                },
            },
        }
    }

    fn send_scroll_key_combo(use_ctrl: bool, to_top: bool, target: HWND) {
        const VK_LCONTROL_U16: u16 = 0xA2;
        const VK_HOME_U16: u16 = 0x24;
        const VK_END_U16: u16 = 0x23;

        if unsafe { GetForegroundWindow() } != target {
            let _ = unsafe { SetForegroundWindow(target) };
            std::thread::sleep(Duration::from_millis(12));
        }
        let vk = if to_top { VK_HOME_U16 } else { VK_END_U16 };
        let mut seq = Vec::with_capacity(4);
        if use_ctrl {
            seq.push(make_key_input(VK_LCONTROL_U16, false, false));
        }
        seq.push(make_key_input(vk, false, true));
        seq.push(make_key_input(vk, true, true));
        if use_ctrl {
            seq.push(make_key_input(VK_LCONTROL_U16, true, false));
        }
        unsafe {
            let _ = SendInput(&seq, std::mem::size_of::<INPUT>() as i32);
        }
    }

    pub(super) fn execute_smart_scroll_to_edge_win32(
        target_window_hwnd: isize,
        to_top: bool,
        prefer_foreground_window: bool,
    ) -> SmartScrollAction {
        let mut target = if target_window_hwnd != 0 {
            HWND(target_window_hwnd as *mut c_void)
        } else {
            HWND(null_mut())
        };
        if target.0.is_null() || !unsafe { IsWindow(Some(target)) }.as_bool() {
            target = unsafe { GetForegroundWindow() };
        }
        if !target.0.is_null() && unsafe { IsWindow(Some(target)) }.as_bool() {
            let root = unsafe { GetAncestor(target, GA_ROOT) };
            if !root.0.is_null() && unsafe { IsWindow(Some(root)) }.as_bool() {
                target = root;
            }
        }
        if target.0.is_null()
            || !unsafe { IsWindow(Some(target)) }.as_bool()
            || is_protected_shell_window(target)
        {
            return SmartScrollAction::BlockedSystemShell;
        }

        // Layer 1: UIA ScrollPattern（零焦点破坏 + 40/60ms 超时护栏）
        let uia_res = try_uia_scroll_to_edge(target, to_top, prefer_foreground_window);
        if uia_res.scrolled {
            t3k_debug!("SmartScrollController: Layer1 UIA ScrollPattern succeeded (to_top={to_top})");
            return SmartScrollAction::UiaScrollPattern;
        }

        // Layer 2: Win32 原生 WS_VSCROLL 滚动条控件直达与位移验证
        if try_win32_native_vscroll(target, to_top, prefer_foreground_window) {
            t3k_debug!("SmartScrollController: Layer2 Win32 WM_VSCROLL succeeded (to_top={to_top})");
            return SmartScrollAction::Win32NativeVScroll;
        }

        // Layer 3: 分应用智能键盘路由 + #189 浏览器地址栏避让 WM_MOUSEWHEEL 脉冲
        let exe_lower = get_process_exe_lower(target);
        let class_lower = get_window_class_name(target).to_ascii_lowercase();
        let title_lower = get_window_title(target).to_ascii_lowercase();
        let strategy = classify_scroll_target_strategy(&exe_lower, &class_lower, &title_lower);

        if !prefer_foreground_window
            && let Some((wheel_target, cursor_pt)) = find_cursor_browser_render_target(target)
            && should_use_browser_wheel_pulse_fallback(
                strategy,
                prefer_foreground_window,
                uia_res.focus_in_browser_chrome,
                true,
            )
        {
            send_browser_wheel_pulse_to_edge(wheel_target, cursor_pt, to_top);
            let detent = if to_top {
                BROWSER_WHEEL_PULSE_DETENT
            } else {
                -BROWSER_WHEEL_PULSE_DETENT
            };
            t3k_debug!(
                "SmartScrollController: Layer3a browser wheel pulse succeeded (to_top={to_top}, exe={exe_lower})"
            );
            return SmartScrollAction::BrowserWheelPulse {
                steps: BROWSER_WHEEL_PULSE_STEPS,
                detent,
            };
        }

        let use_ctrl = matches!(strategy, ScrollTargetStrategy::DocumentCtrlHome)
            || (matches!(strategy, ScrollTargetStrategy::BrowserSmart)
                && uia_res.focus_is_editable_text);
        send_scroll_key_combo(use_ctrl, to_top, target);
        t3k_debug!(
            "SmartScrollController: Layer3b key fallback (to_top={to_top}, exe={exe_lower}, ctrl={use_ctrl})"
        );
        SmartScrollAction::KeyCombo {
            use_ctrl,
            virtual_key: if to_top { "VK_HOME" } else { "VK_END" },
            strategy,
        }
    }
}
