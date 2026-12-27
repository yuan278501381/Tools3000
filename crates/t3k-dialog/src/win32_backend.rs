//! Win32 标准对话框真实导航后端 (`win32_backend.rs`)。
//!
//! 严格对照原 C++ `src/dialog/DialogNavigator.cpp`：
//! - 100% 路径/目录探测经 `t3k_system::safe_path::probe_path_safe`（0 裸 `GetFileAttributesW` / `SHGetFileInfoW`）；
//! - 5 类标准 Win32 对话框完整识别与执行（Modern `IFileDialog` / Legacy Explorer / Classic OFN `lst1` /
//!   `SHBrowseForFolder` / `CustomExtractPathDialog`），严禁全局 `SendInput`；
//! - 有界 `IUIAutomation` 辅助与非标准对话框（WPS / Qt5/6 / JetBrains）已内聚拆分至 `win32_uia.rs`。

use std::ffi::c_void;
use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::Duration;

use t3k_logging::{t3k_debug, t3k_info};
use t3k_system::safe_path::{classify_path_media, has_valid_unc_share_syntax};

use crate::constants::{
    CTRL_ID_ADDRESS_EDIT, CTRL_ID_ALT_OK, CTRL_ID_APPLY_BUTTON, CTRL_ID_BACK_BUTTON,
    CTRL_ID_CANCEL, CTRL_ID_FILE_NAME_COMBO, CTRL_ID_FILE_NAME_EDIT, CTRL_ID_FILE_TYPE_COMBO,
    CTRL_ID_LST1, CTRL_ID_OK, CTRL_ID_WIZARD_BACK_1002, CTRL_ID_WIZARD_BACK_1028,
    CTRL_ID_WIZARD_BACK_1044, DIALOG_CROSS_PROCESS_TIMEOUT_MS, DIALOG_NAV_VERIFY_STEP_MS,
    DIALOG_TEXT_READ_TIMEOUT_MS,
};
use crate::navigator::{
    DialogControlSnapshot, DialogNavigationBackend, NavigationPlan, NavigationStrategy,
    NonStandardDialogInspection, is_back_button_label, is_installer_process,
    is_progress_static_label, is_title_progress_keyword, is_title_property_sheet_suffix,
    is_title_wizard_keyword,
};
pub use crate::navigator::{
    is_heavy_pruned_uia_control_type_id, normalize_compare_path, paths_equal_ignore_case,
};
use crate::policy::{
    DialogArchitecture, DialogModeSignals, DialogStructureSignals, NonStandardDialogKind,
    can_use_modern_filename_box_fallback, classify_dialog_architecture, classify_dialog_mode,
    classify_non_standard_dialog_candidate, is_custom_extract_path_dialog_process,
    is_wps_office_process_name, looks_like_local_or_unc_path_text,
};
use crate::tracker::{SafePathProber, SystemSafePathProber};

/// Win32 / UIA 真实对话框导航后端。
pub struct Win32DialogNavigationBackend {
    prober: Arc<dyn SafePathProber>,
}

impl Default for Win32DialogNavigationBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl Win32DialogNavigationBackend {
    pub fn new() -> Self {
        Self {
            prober: Arc::new(SystemSafePathProber),
        }
    }

    pub fn with_prober(prober: Arc<dyn SafePathProber>) -> Self {
        Self { prober }
    }
}

impl DialogNavigationBackend for Win32DialogNavigationBackend {
    fn execute_plan(&self, dialog_hwnd: usize, plan: &NavigationPlan) -> Result<(), String> {
        if dialog_hwnd == 0 {
            return Err("invalid dialog hwnd".to_string());
        }
        if plan.strategy == NavigationStrategy::Unsupported {
            return Err(format!("unsupported dialog navigation: {}", plan.reason));
        }
        #[cfg(windows)]
        {
            win32_impl::execute_plan_win32(dialog_hwnd, plan, &*self.prober)
        }
        #[cfg(not(windows))]
        {
            let _ = plan;
            Err("Win32 navigation backend unavailable on non-Windows target".to_string())
        }
    }

    fn inspect_standard_window(&self, dialog_hwnd: usize) -> Option<DialogControlSnapshot> {
        if dialog_hwnd == 0 {
            return None;
        }
        #[cfg(windows)]
        {
            win32_impl::inspect_standard_window_win32(dialog_hwnd, true)
        }
        #[cfg(not(windows))]
        {
            None
        }
    }

    fn inspect_non_standard_window(
        &self,
        dialog_hwnd: usize,
        kind: NonStandardDialogKind,
        is_wps_office: bool,
    ) -> Option<NonStandardDialogInspection> {
        crate::win32_uia::inspect_non_standard_window(
            dialog_hwnd,
            kind,
            is_wps_office,
            &*self.prober,
        )
    }

    fn detect_non_standard_candidate(
        &self,
        dialog_hwnd: usize,
    ) -> Option<(NonStandardDialogKind, bool)> {
        if dialog_hwnd == 0 {
            return None;
        }
        #[cfg(windows)]
        {
            win32_impl::detect_non_standard_candidate_win32(dialog_hwnd)
        }
        #[cfg(not(windows))]
        {
            None
        }
    }

    fn get_current_dialog_folder(&self, dialog_hwnd: usize) -> Option<String> {
        if dialog_hwnd == 0 {
            return None;
        }
        #[cfg(windows)]
        {
            let f = win32_impl::get_current_dialog_folder_win32(dialog_hwnd, &*self.prober);
            if f.is_empty() { None } else { Some(f) }
        }
        #[cfg(not(windows))]
        {
            None
        }
    }

    fn get_selected_path(&self, dialog_hwnd: usize) -> Option<String> {
        if dialog_hwnd == 0 {
            return None;
        }
        #[cfg(windows)]
        {
            let s = win32_impl::get_selected_path_win32(dialog_hwnd, &*self.prober);
            if s.is_empty() { None } else { Some(s) }
        }
        #[cfg(not(windows))]
        {
            None
        }
    }
}

#[cfg(windows)]
pub(crate) mod win32_impl {
    use super::*;
    use crate::navigator::sanitize_shell_text;
    use crate::win32_uia::{
        find_breadcrumb_blank_client_x_via_uia, navigate_non_standard_uia,
        uia_get_address_bar_path, uia_get_selected_shell_child, uia_set_value_text,
    };
    use windows::Win32::Foundation::{
        CloseHandle, FreeLibrary, HINSTANCE, HWND, LPARAM, RECT, WPARAM,
    };
    use windows::Win32::System::LibraryLoader::{
        LOAD_LIBRARY_AS_DATAFILE, LOAD_LIBRARY_AS_IMAGE_RESOURCE, LoadLibraryExW,
    };
    use windows::Win32::System::Threading::{
        GetCurrentProcessId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{MAPVK_VK_TO_VSC, MapVirtualKeyW};
    use windows::Win32::UI::WindowsAndMessaging::{
        BM_CLICK, BN_CLICKED, CBN_EDITCHANGE, EN_CHANGE, ES_MULTILINE, ES_READONLY,
        EnumChildWindows, FindWindowExW, GA_ROOT, GA_ROOTOWNER, GWL_STYLE, GetAncestor,
        GetClassNameW, GetClientRect, GetDlgCtrlID, GetDlgItem, GetParent, GetWindowLongPtrW,
        GetWindowRect, GetWindowThreadProcessId, IsChild, IsWindow, IsWindowVisible, LoadStringW,
        PostMessageW, SMTO_ABORTIFHUNG, SMTO_BLOCK, SendMessageTimeoutW, WM_CHAR,
        WM_COMMAND, WM_GETTEXT, WM_GETTEXTLENGTH, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN,
        WM_LBUTTONUP, WM_SETTEXT, WNDENUMPROC,
    };
    use windows::core::{BOOL, PCWSTR, PWSTR};

    pub(crate) const MK_LBUTTON_FLAG: usize = 0x0001;
    const VK_RETURN_CODE: usize = 0x0D;
    const MAKEWORD_CB_NOTIFY: u32 = CBN_EDITCHANGE;

    #[inline]
    pub(crate) fn hwnd_from_usize(raw: usize) -> HWND { HWND(raw as *mut c_void) }
    #[inline]
    fn usize_from_hwnd(h: HWND) -> usize { h.0 as usize }
    #[inline]
    pub(crate) fn is_win(h: HWND) -> bool { !h.0.is_null() && unsafe { IsWindow(Some(h)).as_bool() } }
    #[inline]
    fn is_vis(h: HWND) -> bool { !h.0.is_null() && unsafe { IsWindowVisible(h).as_bool() } }
    #[inline]
    pub(crate) fn win_rect(h: HWND) -> Option<RECT> {
        let mut rc = RECT::default();
        unsafe { GetWindowRect(h, &mut rc) }.ok().map(|_| rc)
    }
    #[inline]
    fn enum_children<T>(parent: HWND, cb: WNDENUMPROC, state: &mut T) {
        unsafe {
            let _ = EnumChildWindows(Some(parent), cb, LPARAM(state as *mut T as isize));
        }
    }
    #[inline]
    fn post_msg(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> bool {
        unsafe { PostMessageW(Some(h), msg, w, l) }.is_ok()
    }
    fn notify_edit_change(edit: HWND) -> Option<HWND> {
        let parent = unsafe { GetParent(edit) }.ok().filter(|p| is_win(*p))?;
        let ctrl_id = unsafe { GetDlgCtrlID(edit) };
        let _ = send_message_timeout_raw(
            parent,
            WM_COMMAND,
            make_wparam(ctrl_id, EN_CHANGE),
            LPARAM(edit.0 as isize),
            DIALOG_CROSS_PROCESS_TIMEOUT_MS,
        );
        Some(parent)
    }

    fn to_wide_nul(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    #[inline]
    fn make_wparam(lo: i32, hi: u32) -> WPARAM {
        WPARAM((lo as u16 as usize) | ((hi as u16 as usize) << 16))
    }

    #[inline]
    pub(crate) fn make_lparam_xy(x: i32, y: i32) -> LPARAM {
        LPARAM(((x as i16 as u16) as isize) | (((y as i16 as u16) as isize) << 16))
    }

    fn send_message_timeout_raw(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        timeout_ms: u32,
    ) -> Option<isize> {
        if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
            return None;
        }
        let mut raw_res: usize = 0;
        let ret = unsafe {
            SendMessageTimeoutW(
                hwnd,
                msg,
                wparam,
                lparam,
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                timeout_ms,
                Some(&mut raw_res),
            )
        };
        if ret.0 == 0 {
            None
        } else {
            Some(raw_res as isize)
        }
    }

    pub(crate) fn get_window_text_timeout(hwnd: HWND, max_chars: usize, timeout_ms: u32) -> String {
        if hwnd.0.is_null() || max_chars < 2 {
            return String::new();
        }
        let mut buf = vec![0u16; max_chars];
        let Some(copied) = send_message_timeout_raw(
            hwnd,
            WM_GETTEXT,
            WPARAM(max_chars),
            LPARAM(buf.as_mut_ptr() as isize),
            timeout_ms,
        ) else {
            return String::new();
        };
        if copied <= 0 {
            return String::new();
        }
        let take = (copied as usize).min(max_chars - 1);
        let nul = buf[..take].iter().position(|&c| c == 0).unwrap_or(take);
        String::from_utf16_lossy(&buf[..nul])
    }

    fn set_window_text_timeout(hwnd: HWND, text: &str, timeout_ms: u32) -> bool {
        let wide = to_wide_nul(text);
        send_message_timeout_raw(
            hwnd,
            WM_SETTEXT,
            WPARAM(0),
            LPARAM(wide.as_ptr() as isize),
            timeout_ms,
        )
        .is_some()
    }

    fn get_class_name(hwnd: HWND) -> String {
        if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
            return String::new();
        }
        let mut buf = [0u16; 96];
        let len = unsafe { GetClassNameW(hwnd, &mut buf) };
        if len <= 0 {
            String::new()
        } else {
            String::from_utf16_lossy(&buf[..len as usize])
        }
    }

    pub(crate) fn get_process_name_from_window(hwnd: HWND) -> String {
        if hwnd.0.is_null() {
            return String::new();
        }
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        if pid == 0 {
            return String::new();
        }
        let Ok(proc_h) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
        else {
            return String::new();
        };
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = unsafe {
            QueryFullProcessImageNameW(
                proc_h,
                windows::Win32::System::Threading::PROCESS_NAME_FORMAT(0),
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
        };
        unsafe {
            let _ = CloseHandle(proc_h);
        }
        if ok.is_err() || len == 0 {
            return String::new();
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        full.rsplit_once(['\\', '/'])
            .map_or(full.clone(), |(_, name)| name.to_string())
    }

    fn is_visible_non_empty_rect(hwnd: HWND) -> bool {
        is_vis(hwnd) && win_rect(hwnd).is_some_and(|rc| rc.right > rc.left && rc.bottom > rc.top)
    }

    #[inline]
    fn is_edit_readonly(hwnd: HWND) -> bool {
        let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
        (style & ES_READONLY as u32) != 0
    }

    #[inline]
    fn is_edit_multiline(hwnd: HWND) -> bool {
        let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
        (style & ES_MULTILINE as u32) != 0
    }

    fn is_combo_box_class(hwnd: HWND) -> bool {
        let cls = get_class_name(hwnd);
        cls == "ComboBox" || cls == "ComboBoxEx32"
    }

    fn is_direct_breadcrumb_parent(hwnd: HWND) -> bool {
        let Ok(parent) = (unsafe { GetParent(hwnd) }) else {
            return false;
        };
        get_class_name(parent) == "Breadcrumb Parent"
    }

    fn is_address_band_ancestor(hwnd: HWND) -> bool {
        let mut cur = unsafe { GetParent(hwnd) }.ok();
        for _ in 0..5 {
            let Some(p) = cur else {
                break;
            };
            let cls = get_class_name(p);
            if cls.contains("Address")
                || cls.contains("Breadcrumb")
                || cls.contains("ReBar")
                || cls == "WorkerW"
            {
                return true;
            }
            cur = unsafe { GetParent(p) }.ok();
        }
        false
    }

    /// 100% 经 SafePathProber 验证目录存在性（0 裸 GetFileAttributesW）。
    pub(crate) fn is_directory_fast_safe(candidate: &str, prober: &dyn SafePathProber) -> bool {
        if candidate.is_empty() {
            return false;
        }
        let media = classify_path_media(candidate);
        if matches!(
            media,
            t3k_system::safe_path::PathMediaClass::NetworkUnc
                | t3k_system::safe_path::PathMediaClass::Wsl
        ) {
            return has_valid_unc_share_syntax(candidate);
        }
        prober.probe(candidate, false).is_accessible_directory()
    }

    pub(crate) fn is_path_existing_fast_safe(candidate: &str, prober: &dyn SafePathProber) -> bool {
        if candidate.is_empty() {
            return false;
        }
        let media = classify_path_media(candidate);
        if matches!(
            media,
            t3k_system::safe_path::PathMediaClass::NetworkUnc
                | t3k_system::safe_path::PathMediaClass::Wsl
        ) {
            return has_valid_unc_share_syntax(candidate);
        }
        prober.probe(candidate, false).is_ok()
    }

    pub(crate) fn extract_existing_directory(shell_text: &str, prober: &dyn SafePathProber) -> String {
        let text = sanitize_shell_text(shell_text);
        let bytes = text.as_bytes();
        for i in 0..bytes.len().saturating_sub(2) {
            let drive = bytes[i].is_ascii_alphabetic()
                && bytes[i + 1] == b':'
                && (bytes[i + 2] == b'\\' || bytes[i + 2] == b'/');
            let unc = bytes[i] == b'\\' && bytes[i + 1] == b'\\' && i + 3 < bytes.len();
            if !drive && !unc {
                continue;
            }
            if !text.is_char_boundary(i) {
                continue;
            }
            let cand = &text[i..];
            if is_directory_fast_safe(cand, prober) {
                return cand.to_string();
            }
        }
        String::new()
    }

    fn system_comdlg_strings() -> &'static (String, String) {
        static CACHE: OnceLock<(String, String)> = OnceLock::new();
        CACHE.get_or_init(|| {
            let dll = to_wide_nul("comdlg32.dll");
            let Ok(mod_h) = (unsafe {
                LoadLibraryExW(
                    PCWSTR(dll.as_ptr()),
                    None,
                    LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE,
                )
            }) else {
                return (String::new(), String::new());
            };
            let load_label = |id: u32| -> String {
                let mut buf = [0u16; 64];
                let len = unsafe {
                    LoadStringW(
                        Some(HINSTANCE(mod_h.0)),
                        id,
                        PWSTR(buf.as_mut_ptr()),
                        buf.len() as i32,
                    )
                };
                if len <= 0 || len >= 40 {
                    return String::new();
                }
                let s = String::from_utf16_lossy(&buf[..len as usize]);
                if s.contains('%') || s.contains('\n') {
                    String::new()
                } else {
                    s
                }
            };
            let pair = (load_label(388), load_label(389));
            unsafe {
                let _ = FreeLibrary(mod_h);
            }
            pair
        })
    }

    fn find_editable_child_edit_recursive(parent: HWND, require_visible: bool) -> Option<HWND> {
        struct SearchCtx {
            result: Option<HWND>,
            require_visible: bool,
        }
        unsafe extern "system" fn cb(child: HWND, lparam: LPARAM) -> BOOL {
            let ctx = unsafe { &mut *(lparam.0 as *mut SearchCtx) };
            if get_class_name(child) == "Edit" {
                if is_edit_readonly(child) {
                    return BOOL(1);
                }
                if ctx.require_visible && !unsafe { IsWindowVisible(child).as_bool() } {
                    return BOOL(1);
                }
                ctx.result = Some(child);
                return BOOL(0);
            }
            BOOL(1)
        }
        if parent.0.is_null() || !unsafe { IsWindow(Some(parent)).as_bool() } {
            return None;
        }
        let mut ctx = SearchCtx { result: None, require_visible };
        enum_children(parent, Some(cb), &mut ctx);
        ctx.result
    }

    fn is_installer_window_class(hwnd: HWND) -> bool {
        let cls = get_class_name(hwnd);
        !cls.is_empty()
            && ["TSetupForm", "TWizardForm", "TFolderTreeView", "TNewNotebook", "WixBurn", "InstallShield", "MsiDialogCloseClass"]
                .iter()
                .any(|k| cls.contains(k))
    }

    #[derive(Default)]
    struct RawDialogHandles {
        snapshot: DialogControlSnapshot,
        signals: DialogStructureSignals,
        address_edit_41477: Option<HWND>,
        breadcrumb_parent: Option<HWND>,
        address_toolbar: Option<HWND>,
        file_name_edit: Option<HWND>,
        file_name_combo: Option<HWND>,
        custom_path_edit: Option<HWND>,
        ok_button: Option<HWND>,
        has_lst1_1120: bool,
        has_progress_bar: bool,
        has_animation: bool,
        has_progress_text: bool,
        best_visible_file_edit: Option<HWND>,
        best_any_file_edit: Option<HWND>,
        best_visible_edit_top: i32,
        best_any_edit_top: i32,
    }

    fn inspect_standard_handles(
        dialog_hwnd: usize,
        allow_current_process: bool,
    ) -> Option<RawDialogHandles> {
        let dlg = hwnd_from_usize(dialog_hwnd);
        if dlg.0.is_null() || !unsafe { IsWindow(Some(dlg)).as_bool() } {
            return None;
        }

        let mut out = RawDialogHandles {
            best_visible_edit_top: i32::MIN,
            best_any_edit_top: i32::MIN,
            ..Default::default()
        };
        out.snapshot.dialog_hwnd = dialog_hwnd;

        let root_class = get_class_name(dlg);
        if root_class.eq_ignore_ascii_case("OperationStatusWindow") {
            out.snapshot.is_progress_or_transfer = true;
            return Some(out);
        }
        let anc_root = unsafe { GetAncestor(dlg, GA_ROOT) };
        if !anc_root.0.is_null()
            && anc_root != dlg
            && get_class_name(anc_root).eq_ignore_ascii_case("OperationStatusWindow")
        {
            out.snapshot.is_progress_or_transfer = true;
            return Some(out);
        }

        if root_class != "#32770" {
            return Some(out);
        }

        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(dlg, Some(&mut pid));
        }
        if pid == 0 || (!allow_current_process && pid == unsafe { GetCurrentProcessId() }) {
            return Some(out);
        }

        out.snapshot.dialog_title = get_window_text_timeout(dlg, 256, DIALOG_CROSS_PROCESS_TIMEOUT_MS);
        out.snapshot.process_name = get_process_name_from_window(dlg);
        out.signals.is_custom_extract_path_host =
            is_custom_extract_path_dialog_process(&out.snapshot.process_name);

        if is_title_progress_keyword(&out.snapshot.dialog_title) {
            out.snapshot.is_progress_or_transfer = true;
        }
        if is_title_property_sheet_suffix(&out.snapshot.dialog_title)
            || unsafe { GetDlgItem(Some(dlg), 0x3021).is_ok() }
            || unsafe { GetDlgItem(Some(dlg), CTRL_ID_APPLY_BUTTON).is_ok() }
        {
            out.snapshot.is_property_sheet = true;
            out.signals.has_apply_button = true;
        }

        unsafe extern "system" fn enum_child_cb(child: HWND, lparam: LPARAM) -> BOOL {
            let st = unsafe { &mut *(lparam.0 as *mut RawDialogHandles) };
            st.signals.total_controls += 1;

            let cls = get_class_name(child);
            let ctrl_id = unsafe { GetDlgCtrlID(child) };

            if cls == "SHELLDLL_DefView" {
                st.signals.has_def_view = true;
            } else if cls == "DirectUIHWND" || cls == "DUIViewWndClassName" {
                st.signals.has_direct_ui = true;
            } else if cls == "Address Band Root" {
                st.signals.has_address_band = true;
            } else if cls == "Breadcrumb Parent" {
                st.signals.has_address_band = true;
                if st.breadcrumb_parent.is_none() {
                    st.breadcrumb_parent = Some(child);
                }
            } else if cls == "ToolbarWindow32" {
                if is_address_band_ancestor(child) {
                    st.signals.has_address_band = true;
                    let child_direct = is_direct_breadcrumb_parent(child);
                    let existing_direct = st
                        .address_toolbar
                        .is_some_and(is_direct_breadcrumb_parent);
                    if st.address_toolbar.is_none()
                        || (child_direct && (!existing_direct || is_visible_non_empty_rect(child)))
                        || (!existing_direct
                            && is_visible_non_empty_rect(child)
                            && !st
                                .address_toolbar
                                .is_some_and(is_visible_non_empty_rect))
                    {
                        st.address_toolbar = Some(child);
                    }
                }
            } else if cls == "NamespaceTreeControl" || cls == "SysTreeView32" {
                st.signals.has_tree_view = true;
            } else if cls == "SysTabControl32" {
                st.signals.has_tab_control = true;
                st.snapshot.is_property_sheet = true;
            } else if cls == "msctls_progress32" {
                if !is_address_band_ancestor(child) {
                    st.has_progress_bar = true;
                }
            } else if cls == "SysAnimate32" {
                st.has_animation = true;
            } else if cls == "ListBox" && ctrl_id == CTRL_ID_LST1 {
                st.has_lst1_1120 = true;
            } else if cls == "ComboBoxEx32" || cls == "ComboBox" {
                st.signals.has_any_combo_box = true;
                if ctrl_id == CTRL_ID_FILE_TYPE_COMBO || ctrl_id == 0x0470 {
                    st.signals.has_file_type_combo_1136 = true;
                } else if ctrl_id == CTRL_ID_FILE_NAME_COMBO || ctrl_id == 0x047C {
                    st.signals.has_file_name_combo_1148 = true;
                    if st.file_name_combo.is_none() {
                        st.file_name_combo = Some(child);
                    }
                }
                if !st.signals.has_editable_path_input
                    && find_editable_child_edit_recursive(child, false).is_some()
                {
                    st.signals.has_editable_path_input = true;
                }
            } else if cls == "Edit" {
                if !is_edit_readonly(child)
                    && !is_edit_multiline(child)
                    && ctrl_id != CTRL_ID_ADDRESS_EDIT
                {
                    st.signals.has_editable_path_input = true;
                }
                if ctrl_id == CTRL_ID_ADDRESS_EDIT {
                    if st.address_edit_41477.is_none()
                        || unsafe { IsWindowVisible(child).as_bool() }
                    {
                        st.address_edit_41477 = Some(child);
                    }
                } else if ctrl_id == CTRL_ID_FILE_NAME_EDIT
                    || ctrl_id == 0x0480
                    || ctrl_id == 0x047C
                {
                    st.signals.has_file_name_edit_1152 = true;
                    if st.file_name_edit.is_none()
                        || (unsafe { IsWindowVisible(child).as_bool() } && !is_edit_readonly(child))
                    {
                        st.file_name_edit = Some(child);
                    }
                } else if !is_edit_readonly(child) {
                    let mut rc = RECT::default();
                    if unsafe { GetWindowRect(child, &mut rc).is_ok() } {
                        if unsafe { IsWindowVisible(child).as_bool() }
                            && rc.top > st.best_visible_edit_top
                        {
                            st.best_visible_edit_top = rc.top;
                            st.best_visible_file_edit = Some(child);
                        }
                        if rc.top > st.best_any_edit_top {
                            st.best_any_edit_top = rc.top;
                            st.best_any_file_edit = Some(child);
                        }
                    }
                }
            } else if cls == "Button" {
                if ctrl_id == 0x3021 || ctrl_id == CTRL_ID_APPLY_BUTTON {
                    st.signals.has_apply_button = true;
                    st.snapshot.is_property_sheet = true;
                } else if ctrl_id == 0x3023
                    || ctrl_id == CTRL_ID_BACK_BUTTON
                    || ctrl_id == CTRL_ID_WIZARD_BACK_1002
                    || ctrl_id == CTRL_ID_WIZARD_BACK_1028
                    || ctrl_id == CTRL_ID_WIZARD_BACK_1044
                {
                    st.signals.has_back_button = true;
                } else if ctrl_id == CTRL_ID_OK || ctrl_id == CTRL_ID_ALT_OK {
                    st.signals.has_ok_button = true;
                    if st.ok_button.is_none() || ctrl_id == CTRL_ID_OK {
                        st.ok_button = Some(child);
                    }
                } else if ctrl_id == CTRL_ID_CANCEL {
                    st.signals.has_cancel_button = true;
                }
                let btn_text = get_window_text_timeout(child, 64, DIALOG_CROSS_PROCESS_TIMEOUT_MS);
                if !btn_text.is_empty() {
                    if st.ok_button == Some(child) {
                        st.snapshot.ok_button_text = btn_text.clone();
                    }
                    if is_back_button_label(&btn_text) {
                        st.signals.has_back_button = true;
                    }
                }
            } else if cls == "Static" {
                let text = get_window_text_timeout(child, 128, DIALOG_CROSS_PROCESS_TIMEOUT_MS);
                if !text.is_empty() && is_progress_static_label(&text) {
                    st.has_progress_text = true;
                }
            }
            BOOL(1)
        }

        enum_children(dlg, Some(enum_child_cb), &mut out);

        if out.file_name_edit.is_none()
            && let Some(combo) = out.file_name_combo
        {
            out.file_name_edit = find_editable_child_edit_recursive(combo, true)
                .or_else(|| find_editable_child_edit_recursive(combo, false));
        }
        if out.file_name_edit.is_none() {
            out.file_name_edit = out.best_visible_file_edit.or(out.best_any_file_edit);
        }
        // Classic OFN 含 lst1 (1120) 且具备可编辑文件名框时标记信号
        if out.has_lst1_1120 && out.file_name_edit.is_some() {
            out.signals.has_file_name_edit_1152 = true;
        }

        let has_file_core = out.signals.has_def_view || out.signals.has_tree_view;
        if !has_file_core && (out.has_progress_bar || out.has_animation || out.has_progress_text) {
            out.snapshot.is_progress_or_transfer = true;
        }
        out.signals.has_progress_indicator = out.snapshot.is_progress_or_transfer
            || out.has_progress_bar
            || out.has_animation
            || out.has_progress_text;

        let arch = classify_dialog_architecture(&out.signals);
        out.snapshot.architecture = arch;
        if arch == DialogArchitecture::CustomExtractPathDialog {
            out.snapshot.is_property_sheet = false;
            out.custom_path_edit = find_custom_extract_path_edit_control(dlg);
            if let Some(ce) = out.custom_path_edit {
                out.file_name_edit = Some(ce);
            }
        }

        let root_owner = unsafe { GetAncestor(dlg, GA_ROOTOWNER) };
        let owner_proc = if !root_owner.0.is_null() && root_owner != dlg {
            get_process_name_from_window(root_owner)
        } else {
            String::new()
        };
        out.snapshot.is_installer_or_wizard = is_installer_process(&out.snapshot.process_name)
            || is_installer_process(&owner_proc)
            || is_installer_window_class(dlg)
            || (!root_owner.0.is_null() && is_installer_window_class(root_owner))
            || is_title_wizard_keyword(&out.snapshot.dialog_title)
            || out.signals.has_back_button;

        if arch != DialogArchitecture::Unknown {
            if out.snapshot.ok_button_text.is_empty()
                && let Some(ok_btn) = out.ok_button
            {
                out.snapshot.ok_button_text =
                    get_window_text_timeout(ok_btn, 64, DIALOG_CROSS_PROCESS_TIMEOUT_MS);
            }
            let file_name_has_initial_text = out
                .file_name_edit
                .and_then(|eh| {
                    send_message_timeout_raw(
                        eh,
                        WM_GETTEXTLENGTH,
                        WPARAM(0),
                        LPARAM(0),
                        DIALOG_CROSS_PROCESS_TIMEOUT_MS,
                    )
                })
                .is_some_and(|len| len > 0);
            let (sys_open, sys_save) = system_comdlg_strings();
            let mode_sig = DialogModeSignals {
                architecture: arch,
                has_direct_ui: out.signals.has_direct_ui,
                has_def_view: out.signals.has_def_view,
                has_file_type_combo_1136: out.signals.has_file_type_combo_1136,
                has_file_name_edit_1152: out.signals.has_file_name_edit_1152
                    || out.file_name_edit.is_some(),
                file_name_edit_has_initial_text: file_name_has_initial_text,
                ok_button_text: out.snapshot.ok_button_text.clone(),
                dialog_title: out.snapshot.dialog_title.clone(),
                system_open_button_text: sys_open.clone(),
                system_save_button_text: sys_save.clone(),
            };
            out.snapshot.mode = classify_dialog_mode(&mode_sig);
        }

        out.snapshot.has_address_edit_41477 = out.address_edit_41477.is_some();
        out.snapshot.has_breadcrumb_parent = out.breadcrumb_parent.is_some();
        out.snapshot.has_address_toolbar = out.address_toolbar.is_some();
        out.snapshot.has_file_name_edit = out.file_name_edit.is_some();
        out.snapshot.has_custom_path_edit = out.custom_path_edit.is_some();
        out.snapshot.has_shell_view = out.signals.has_def_view;
        Some(out)
    }

    pub(super) fn inspect_standard_window_win32(
        dialog_hwnd: usize,
        allow_current_process: bool,
    ) -> Option<DialogControlSnapshot> {
        inspect_standard_handles(dialog_hwnd, allow_current_process).map(|h| h.snapshot)
    }

    fn find_custom_extract_path_edit_control(dialog_hwnd: HWND) -> Option<HWND> {
        struct Cand {
            best_hwnd: Option<HWND>,
            best_score: i32,
            best_top: i32,
        }
        unsafe extern "system" fn cb(child: HWND, lparam: LPARAM) -> BOOL {
            let c = unsafe { &mut *(lparam.0 as *mut Cand) };
            if get_class_name(child) != "Edit" {
                return BOOL(1);
            }
            if unsafe { GetDlgCtrlID(child) } == CTRL_ID_ADDRESS_EDIT
                || is_edit_readonly(child)
                || is_edit_multiline(child)
            {
                return BOOL(1);
            }
            let top = win_rect(child).map_or(i32::MAX, |rc| rc.top);
            let visible = is_vis(child);
            let in_combo = unsafe { GetParent(child) }
                .map(is_combo_box_class)
                .unwrap_or(false);
            let cur_text = get_window_text_timeout(child, 520, DIALOG_CROSS_PROCESS_TIMEOUT_MS);
            let has_path = looks_like_local_or_unc_path_text(&cur_text);

            let mut score = 0;
            if has_path {
                score += 400;
            }
            if in_combo {
                score += 200;
            }
            if visible {
                score += 100;
            }
            if c.best_hwnd.is_none()
                || score > c.best_score
                || (score == c.best_score && top < c.best_top)
            {
                c.best_hwnd = Some(child);
                c.best_score = score;
                c.best_top = top;
            }
            BOOL(1)
        }
        let mut cand = Cand { best_hwnd: None, best_score: -1, best_top: i32::MAX };
        enum_children(dialog_hwnd, Some(cb), &mut cand);
        cand.best_hwnd
    }

    fn find_path_edit_control(dialog_hwnd: HWND) -> Option<HWND> {
        #[derive(Default)]
        struct EditCands {
            visible_edt_1152: Option<HWND>,
            any_edt_1152: Option<HWND>,
            visible_cmb_1148_edit: Option<HWND>,
            any_cmb_1148_edit: Option<HWND>,
            best_visible_edit: Option<HWND>,
            best_any_edit: Option<HWND>,
            best_visible_top: i32,
            best_any_top: i32,
        }
        unsafe extern "system" fn cb(child: HWND, lparam: LPARAM) -> BOOL {
            let c = unsafe { &mut *(lparam.0 as *mut EditCands) };
            let cls = get_class_name(child);
            let ctrl_id = unsafe { GetDlgCtrlID(child) };
            if cls == "Edit" {
                if ctrl_id == CTRL_ID_ADDRESS_EDIT || is_edit_readonly(child) {
                    return BOOL(1);
                }
                let vis = unsafe { IsWindowVisible(child).as_bool() };
                if ctrl_id == CTRL_ID_FILE_NAME_EDIT || ctrl_id == 0x0480 {
                    if vis && c.visible_edt_1152.is_none() {
                        c.visible_edt_1152 = Some(child);
                    }
                    if c.any_edt_1152.is_none() {
                        c.any_edt_1152 = Some(child);
                    }
                    return BOOL(1);
                }
                let mut rc = RECT::default();
                if unsafe { GetWindowRect(child, &mut rc).is_ok() } {
                    if vis && rc.top > c.best_visible_top {
                        c.best_visible_top = rc.top;
                        c.best_visible_edit = Some(child);
                    }
                    if rc.top > c.best_any_top {
                        c.best_any_top = rc.top;
                        c.best_any_edit = Some(child);
                    }
                }
            } else if cls == "ComboBoxEx32" || cls == "ComboBox" {
                if ctrl_id == CTRL_ID_FILE_NAME_COMBO || ctrl_id == 0x047C {
                    if c.visible_cmb_1148_edit.is_none() {
                        c.visible_cmb_1148_edit = find_editable_child_edit_recursive(child, true);
                    }
                    if c.any_cmb_1148_edit.is_none() {
                        c.any_cmb_1148_edit = find_editable_child_edit_recursive(child, false);
                    }
                } else if let Some(inner) = find_editable_child_edit_recursive(child, true) {
                    let mut rc = RECT::default();
                    if unsafe { GetWindowRect(inner, &mut rc).is_ok() }
                        && rc.top > c.best_visible_top
                    {
                        c.best_visible_top = rc.top;
                        c.best_visible_edit = Some(inner);
                    }
                }
            }
            BOOL(1)
        }
        let mut cands = EditCands { best_visible_top: i32::MIN, best_any_top: i32::MIN, ..Default::default() };
        enum_children(dialog_hwnd, Some(cb), &mut cands);
        cands
            .visible_edt_1152
            .or(cands.visible_cmb_1148_edit)
            .or(cands.any_edt_1152)
            .or(cands.any_cmb_1148_edit)
            .or(cands.best_visible_edit)
            .or(cands.best_any_edit)
    }

    pub(crate) fn find_safe_address_edit_41477(
        dialog_hwnd: HWND,
        dialog_rect: RECT,
        require_visible: bool,
    ) -> Option<HWND> {
        let dialog_w = dialog_rect.right - dialog_rect.left;
        let dialog_h = dialog_rect.bottom - dialog_rect.top;
        if dialog_w <= 0 || dialog_h <= 0 {
            return None;
        }
        struct Ctx {
            dialog_hwnd: HWND,
            dialog_rect: RECT,
            dialog_w: i32,
            dialog_h: i32,
            require_visible: bool,
            visible_found: Option<HWND>,
            hidden_found: Option<HWND>,
        }
        unsafe extern "system" fn cb(child: HWND, lparam: LPARAM) -> BOOL {
            let c = unsafe { &mut *(lparam.0 as *mut Ctx) };
            if unsafe { GetDlgCtrlID(child) } != CTRL_ID_ADDRESS_EDIT {
                return BOOL(1);
            }
            let is_vis = unsafe { IsWindowVisible(child).as_bool() };
            if c.require_visible && !is_vis {
                return BOOL(1);
            }
            if get_class_name(child) != "Edit" {
                return BOOL(1);
            }
            let mut rc = RECT::default();
            if unsafe { GetWindowRect(child, &mut rc).is_err() } {
                return BOOL(1);
            }
            let w = rc.right - rc.left;
            let h = rc.bottom - rc.top;
            let center_x = rc.left + w / 2;
            let belongs = unsafe { GetAncestor(child, GA_ROOT) } == c.dialog_hwnd
                || unsafe { IsChild(c.dialog_hwnd, child).as_bool() };
            let in_upper_band = rc.top >= c.dialog_rect.top
                && rc.bottom <= c.dialog_rect.top + c.dialog_h * 45 / 100;
            let not_search = center_x <= c.dialog_rect.left + c.dialog_w * 72 / 100;
            let usable = w >= 80 && h >= 12;
            if belongs && in_upper_band && not_search && usable {
                if is_vis {
                    c.visible_found = Some(child);
                    return BOOL(0);
                }
                if c.hidden_found.is_none() {
                    c.hidden_found = Some(child);
                }
            }
            BOOL(1)
        }
        let mut ctx = Ctx {
            dialog_hwnd,
            dialog_rect,
            dialog_w,
            dialog_h,
            require_visible,
            visible_found: None,
            hidden_found: None,
        };
        enum_children(dialog_hwnd, Some(cb), &mut ctx);
        ctx.visible_found.or(if require_visible { None } else { ctx.hidden_found })
    }

    fn find_breadcrumb_toolbar(
        dialog_hwnd: HWND,
        handles: &RawDialogHandles,
        prober: &dyn SafePathProber,
    ) -> Option<HWND> {
        if let Some(bc_parent) = handles.breadcrumb_parent
            && unsafe { IsWindow(Some(bc_parent)).as_bool() }
        {
            let cls = to_wide_nul("ToolbarWindow32");
            if let Ok(direct_tb) =
                unsafe { FindWindowExW(Some(bc_parent), None, PCWSTR(cls.as_ptr()), PCWSTR::null()) }
                && is_visible_non_empty_rect(direct_tb)
            {
                return Some(direct_tb);
            }
        }
        if let Some(addr_tb) = handles.address_toolbar
            && is_visible_non_empty_rect(addr_tb)
            && is_direct_breadcrumb_parent(addr_tb)
        {
            return Some(addr_tb);
        }

        struct FindCtx<'a> {
            direct_tb: Option<HWND>,
            fallback_tb: Option<HWND>,
            prober: &'a dyn SafePathProber,
        }
        unsafe extern "system" fn cb(child: HWND, lparam: LPARAM) -> BOOL {
            let c = unsafe { &mut *(lparam.0 as *mut FindCtx<'_>) };
            if !is_visible_non_empty_rect(child) {
                return BOOL(1);
            }
            if get_class_name(child) != "ToolbarWindow32" {
                return BOOL(1);
            }
            if is_direct_breadcrumb_parent(child) {
                c.direct_tb = Some(child);
                return BOOL(0);
            }
            if c.fallback_tb.is_none() && is_address_band_ancestor(child) {
                let mut rc = RECT::default();
                if unsafe { GetClientRect(child, &mut rc).is_ok() }
                    && (rc.right - rc.left) >= 120
                {
                    let txt = get_window_text_timeout(child, 256, DIALOG_CROSS_PROCESS_TIMEOUT_MS);
                    if !extract_existing_directory(&txt, c.prober).is_empty() {
                        c.fallback_tb = Some(child);
                    }
                }
            }
            BOOL(1)
        }
        let mut ctx = FindCtx { direct_tb: None, fallback_tb: None, prober };
        enum_children(dialog_hwnd, Some(cb), &mut ctx);
        ctx.direct_tb.or(ctx.fallback_tb)
    }

    fn activate_address_edit_silently(
        dialog_hwnd: HWND,
        handles: &RawDialogHandles,
        dialog_rect: RECT,
        prober: &dyn SafePathProber,
    ) -> Option<HWND> {
        let target_bar = find_breadcrumb_toolbar(dialog_hwnd, handles, prober);
        let bc_parent = handles
            .breadcrumb_parent
            .filter(|&h| unsafe { IsWindow(Some(h)).as_bool() })
            .or_else(|| {
                target_bar.and_then(|tb| {
                    if is_direct_breadcrumb_parent(tb) {
                        unsafe { GetParent(tb).ok() }
                    } else {
                        None
                    }
                })
            });

        let click_and_wait = |target: HWND, click_x: i32, click_y: i32, max_steps: usize| -> Option<HWND> {
            if target.0.is_null() || !unsafe { IsWindow(Some(target)).as_bool() } {
                return None;
            }
            let lp = make_lparam_xy(click_x, click_y);
            if unsafe { PostMessageW(Some(target), WM_LBUTTONDOWN, WPARAM(MK_LBUTTON_FLAG), lp) }
                .is_err()
            {
                return None;
            }
            let _ = unsafe { PostMessageW(Some(target), WM_LBUTTONUP, WPARAM(0), lp) };
            for _ in 0..max_steps {
                if !unsafe { IsWindow(Some(dialog_hwnd)).as_bool() } {
                    return None;
                }
                thread::sleep(Duration::from_millis(10));
                if let Some(edit) = find_safe_address_edit_41477(dialog_hwnd, dialog_rect, true) {
                    return Some(edit);
                }
            }
            None
        };

        if let Some(tb) = target_bar {
            let mut client_rc = RECT::default();
            if unsafe { GetClientRect(tb, &mut client_rc).is_ok() } {
                let width = client_rc.right - client_rc.left;
                let height = client_rc.bottom - client_rc.top;
                if width >= 24 && height >= 8 {
                    let click_y = (height / 2).max(2);
                    let uia_x = find_breadcrumb_blank_client_x_via_uia(tb);
                    if let Some(ux) = uia_x
                        && ux >= 4
                        && let Some(edit) = click_and_wait(tb, ux, click_y, 12)
                    {
                        return Some(edit);
                    }
                    let right_edge_x = (width - 4).max(4);
                    if Some(right_edge_x) != uia_x
                        && let Some(edit) = click_and_wait(tb, right_edge_x, click_y, 8)
                    {
                        return Some(edit);
                    }
                    if let Some(edit) = click_and_wait(tb, 6, click_y, 6) {
                        return Some(edit);
                    }
                }
            }
        }

        if let Some(bp) = bc_parent
            && is_visible_non_empty_rect(bp)
        {
            let mut prc = RECT::default();
            if unsafe { GetClientRect(bp, &mut prc).is_ok() } {
                let pw = prc.right - prc.left;
                let ph = prc.bottom - prc.top;
                if pw >= 24
                    && ph >= 8
                    && let Some(edit) = click_and_wait(bp, (pw - 4).max(4), (ph / 2).max(2), 8)
                {
                    return Some(edit);
                }
            }
        }
        None
    }

    pub(crate) fn get_current_dialog_folder_fast(
        dialog_hwnd: HWND,
        cached_toolbar: &mut Option<HWND>,
        prober: &dyn SafePathProber,
    ) -> String {
        if dialog_hwnd.0.is_null() || !unsafe { IsWindow(Some(dialog_hwnd)).as_bool() } {
            return String::new();
        }
        if let Some(tb) = *cached_toolbar
            && is_visible_non_empty_rect(tb)
        {
            let txt = get_window_text_timeout(tb, 520, DIALOG_CROSS_PROCESS_TIMEOUT_MS);
            let dir = extract_existing_directory(&txt, prober);
            if !dir.is_empty() {
                return dir;
            }
        }

        struct Probe<'a> {
            found_hwnd: Option<HWND>,
            path: String,
            prober: &'a dyn SafePathProber,
        }
        unsafe extern "system" fn cb(child: HWND, lparam: LPARAM) -> BOOL {
            let p = unsafe { &mut *(lparam.0 as *mut Probe<'_>) };
            if get_class_name(child) != "ToolbarWindow32" || !is_visible_non_empty_rect(child) {
                return BOOL(1);
            }
            let txt = get_window_text_timeout(child, 520, DIALOG_CROSS_PROCESS_TIMEOUT_MS);
            let dir = extract_existing_directory(&txt, p.prober);
            if !dir.is_empty() {
                p.found_hwnd = Some(child);
                p.path = dir;
                return BOOL(0);
            }
            BOOL(1)
        }
        let mut probe = Probe { found_hwnd: None, path: String::new(), prober };
        enum_children(dialog_hwnd, Some(cb), &mut probe);
        if !probe.path.is_empty() {
            *cached_toolbar = probe.found_hwnd;
        }
        probe.path
    }

    pub(super) fn get_current_dialog_folder_win32(
        dialog_hwnd: usize,
        prober: &dyn SafePathProber,
    ) -> String {
        let dlg = hwnd_from_usize(dialog_hwnd);
        let Some(handles) = inspect_standard_handles(dialog_hwnd, true) else {
            return String::new();
        };
        let arch = handles.snapshot.architecture;
        if arch == DialogArchitecture::ModernIFileDialog {
            let mut tb = handles.address_toolbar;
            let fast = get_current_dialog_folder_fast(dlg, &mut tb, prober);
            if !fast.is_empty() {
                return fast;
            }
            let uia_p = uia_get_address_bar_path(dlg, prober);
            if !uia_p.is_empty() {
                return uia_p;
            }
        }
        if matches!(
            arch,
            DialogArchitecture::BrowseForFolder | DialogArchitecture::CustomExtractPathDialog
        ) {
            let edit = if arch == DialogArchitecture::CustomExtractPathDialog {
                handles.custom_path_edit.or(handles.file_name_edit)
            } else {
                handles.file_name_edit
            }
            .or_else(|| find_path_edit_control(dlg));
            if let Some(eh) = edit {
                let txt = get_window_text_timeout(eh, 520, DIALOG_CROSS_PROCESS_TIMEOUT_MS);
                if !txt.is_empty() {
                    if is_directory_fast_safe(&txt, prober) {
                        return txt;
                    }
                    let dir = extract_existing_directory(&txt, prober);
                    if !dir.is_empty() {
                        return dir;
                    }
                }
            }
        }

        struct ChildScan<'a> {
            found: String,
            prober: &'a dyn SafePathProber,
        }
        unsafe extern "system" fn cb(child: HWND, lparam: LPARAM) -> BOOL {
            let cs = unsafe { &mut *(lparam.0 as *mut ChildScan<'_>) };
            let txt = get_window_text_timeout(child, 520, DIALOG_TEXT_READ_TIMEOUT_MS);
            let dir = extract_existing_directory(&txt, cs.prober);
            if !dir.is_empty() {
                cs.found = dir;
                return BOOL(0);
            }
            BOOL(1)
        }
        let mut scan = ChildScan { found: String::new(), prober };
        enum_children(dlg, Some(cb), &mut scan);
        scan.found
    }

    pub(super) fn get_selected_path_win32(
        dialog_hwnd: usize,
        prober: &dyn SafePathProber,
    ) -> String {
        let dlg = hwnd_from_usize(dialog_hwnd);
        let Some(handles) = inspect_standard_handles(dialog_hwnd, true) else {
            return String::new();
        };
        if let Some(eh) = handles.file_name_edit.or_else(|| find_path_edit_control(dlg))
            && unsafe { IsWindow(Some(eh)).as_bool() }
        {
            let txt = get_window_text_timeout(eh, 520, DIALOG_CROSS_PROCESS_TIMEOUT_MS);
            if !txt.is_empty() {
                if is_path_existing_fast_safe(&txt, prober) {
                    return txt;
                }
                let cur = get_current_dialog_folder_win32(dialog_hwnd, prober);
                if !cur.is_empty() {
                    let joined = Path::new(&cur).join(&txt).to_string_lossy().into_owned();
                    if is_path_existing_fast_safe(&joined, prober) {
                        return joined;
                    }
                }
            }
        }
        if handles.snapshot.architecture == DialogArchitecture::ModernIFileDialog {
            let cur = get_current_dialog_folder_win32(dialog_hwnd, prober);
            return uia_get_selected_shell_child(dlg, &cur, prober);
        }
        String::new()
    }

    pub(crate) fn post_return_key_to_hwnd(target: HWND, include_char: bool) {
        if target.0.is_null() || !unsafe { IsWindow(Some(target)).as_bool() } {
            return;
        }
        let scan = unsafe { MapVirtualKeyW(VK_RETURN_CODE as u32, MAPVK_VK_TO_VSC) } as isize;
        let key_down = 1isize | (scan << 16);
        let key_up = key_down | (1isize << 30) | (1isize << 31);
        let _ = unsafe { PostMessageW(Some(target), WM_KEYDOWN, WPARAM(VK_RETURN_CODE), LPARAM(key_down)) };
        if include_char {
            let _ = unsafe { PostMessageW(Some(target), WM_CHAR, WPARAM(VK_RETURN_CODE), LPARAM(key_down)) };
        }
        let _ = unsafe { PostMessageW(Some(target), WM_KEYUP, WPARAM(VK_RETURN_CODE), LPARAM(key_up)) };
    }

    fn fill_post_navigation_file_name(
        dialog_hwnd: HWND,
        handles: &RawDialogHandles,
        file_name: &str,
        confirm_open: bool,
    ) {
        if file_name.is_empty() || !is_win(dialog_hwnd) {
            return;
        }
        let Some(file_edit) = handles.file_name_edit.or_else(|| find_path_edit_control(dialog_hwnd)) else {
            return;
        };
        if unsafe { GetDlgCtrlID(file_edit) } == CTRL_ID_ADDRESS_EDIT
            || !set_window_text_timeout(file_edit, file_name, DIALOG_CROSS_PROCESS_TIMEOUT_MS)
        {
            return;
        }
        let _ = notify_edit_change(file_edit);
        if confirm_open {
            thread::sleep(Duration::from_millis(30));
            if is_win(dialog_hwnd) {
                let ok_btn = handles.ok_button.or_else(|| unsafe { GetDlgItem(Some(dialog_hwnd), CTRL_ID_OK).ok() });
                let ok_lp = ok_btn.map_or(0, |h| h.0 as isize);
                let _ = post_msg(dialog_hwnd, WM_COMMAND, make_wparam(CTRL_ID_OK, BN_CLICKED), LPARAM(ok_lp));
            }
        }
    }

    fn send_or_post_return_key(target: HWND) {
        let scan = unsafe { MapVirtualKeyW(VK_RETURN_CODE as u32, MAPVK_VK_TO_VSC) } as isize;
        let key_down = 1isize | (scan << 16);
        let key_up = key_down | (1isize << 30) | (1isize << 31);
        if send_message_timeout_raw(target, WM_KEYDOWN, WPARAM(VK_RETURN_CODE), LPARAM(key_down), DIALOG_CROSS_PROCESS_TIMEOUT_MS).is_none() {
            let _ = post_msg(target, WM_KEYDOWN, WPARAM(VK_RETURN_CODE), LPARAM(key_down));
        }
        if send_message_timeout_raw(target, WM_KEYUP, WPARAM(VK_RETURN_CODE), LPARAM(key_up), DIALOG_CROSS_PROCESS_TIMEOUT_MS).is_none() {
            let _ = post_msg(target, WM_KEYUP, WPARAM(VK_RETURN_CODE), LPARAM(key_up));
        }
    }

    fn navigate_modern_dialog(
        dialog_hwnd: HWND,
        handles: &RawDialogHandles,
        plan: &NavigationPlan,
        prober: &dyn SafePathProber,
    ) -> Result<(), String> {
        let mut dlg_rect = win_rect(dialog_hwnd).ok_or_else(|| "failed to query modern dialog rect".to_string())?;
        let mut tb = handles.address_toolbar;
        let before_folder = get_current_dialog_folder_fast(dialog_hwnd, &mut tb, prober);
        if !before_folder.is_empty() && paths_equal_ignore_case(&before_folder, &plan.target_folder) {
            if let Some(ref fname) = plan.fill_file_name {
                fill_post_navigation_file_name(dialog_hwnd, handles, fname, plan.confirm_open);
            }
            return Ok(());
        }

        let submit_and_verify = |target_edit: HWND, max_steps: usize| -> bool {
            if !is_win(target_edit) {
                return false;
            }
            let mut text_written = set_window_text_timeout(target_edit, &plan.target_folder, DIALOG_CROSS_PROCESS_TIMEOUT_MS);
            if !text_written {
                text_written = uia_set_value_text(target_edit, &plan.target_folder);
            }
            if !text_written {
                return false;
            }
            send_or_post_return_key(target_edit);
            let mut local_tb = tb;
            for step in 0..max_steps {
                thread::sleep(Duration::from_millis(DIALOG_NAV_VERIFY_STEP_MS));
                if !is_win(dialog_hwnd) {
                    return false;
                }
                let cur = get_current_dialog_folder_fast(dialog_hwnd, &mut local_tb, prober);
                if !cur.is_empty()
                    && (paths_equal_ignore_case(&cur, &plan.target_folder)
                        || (!is_vis(target_edit) && !before_folder.is_empty() && !paths_equal_ignore_case(&cur, &before_folder)))
                {
                    return true;
                }
                if step == 4 && is_vis(target_edit) {
                    let scan = unsafe { MapVirtualKeyW(VK_RETURN_CODE as u32, MAPVK_VK_TO_VSC) } as isize;
                    let _ = post_msg(target_edit, WM_CHAR, WPARAM(VK_RETURN_CODE), LPARAM(1isize | (scan << 16)));
                }
            }
            let fallback_cur = uia_get_address_bar_path(dialog_hwnd, prober);
            !fallback_cur.is_empty()
                && (paths_equal_ignore_case(&fallback_cur, &plan.target_folder)
                    || (!is_vis(target_edit) && !before_folder.is_empty() && !paths_equal_ignore_case(&fallback_cur, &before_folder)))
        };

        // 通道 1：已可见 Edit 41477
        let mut visible_edit = find_safe_address_edit_41477(dialog_hwnd, dlg_rect, true);
        if let Some(ve) = visible_edit && submit_and_verify(ve, 14) {
            t3k_info!("Modern 编辑框 41477 地址导航成功: {}", plan.target_folder);
            if let Some(ref fname) = plan.fill_file_name {
                fill_post_navigation_file_name(dialog_hwnd, handles, fname, plan.confirm_open);
            }
            return Ok(());
        }

        // 通道 2：静默点击 Breadcrumb Parent 空白区展开 Edit 41477
        if visible_edit.is_none() {
            visible_edit = activate_address_edit_silently(dialog_hwnd, handles, dlg_rect, prober);
            if visible_edit.is_none()
                && is_win(dialog_hwnd)
                && { thread::sleep(Duration::from_millis(80)); true }
                && let Some(refreshed) = inspect_standard_handles(usize_from_hwnd(dialog_hwnd), true)
                && let Some(rc) = win_rect(dialog_hwnd)
            {
                dlg_rect = rc;
                visible_edit = find_safe_address_edit_41477(dialog_hwnd, dlg_rect, true)
                    .or_else(|| activate_address_edit_silently(dialog_hwnd, &refreshed, dlg_rect, prober));
            }
        }
        if let Some(ve) = visible_edit && is_vis(ve) && submit_and_verify(ve, 16) {
            t3k_info!("Modern 面包屑展开 41477 导航成功: {}", plan.target_folder);
            if let Some(ref fname) = plan.fill_file_name {
                fill_post_navigation_file_name(dialog_hwnd, handles, fname, plan.confirm_open);
            }
            return Ok(());
        }

        // 通道 3：底部 Edit 1152 带尾斜杠安全回退（仅 OpenFile / SaveFile，绝不触碰 PickFolder）
        if can_use_modern_filename_box_fallback(handles.snapshot.architecture, handles.snapshot.mode, handles.snapshot.is_installer_or_wizard)
            && navigate_legacy_dialog(dialog_hwnd, handles, plan, true, prober).is_ok()
        {
            return Ok(());
        }

        // 通道 4：隐藏 Edit 41477 保守直写
        if let Some(he) = find_safe_address_edit_41477(dialog_hwnd, dlg_rect, false)
            && Some(he) != visible_edit
            && submit_and_verify(he, 8)
        {
            if let Some(ref fname) = plan.fill_file_name {
                fill_post_navigation_file_name(dialog_hwnd, handles, fname, plan.confirm_open);
            }
            return Ok(());
        }

        Err("modern dialog navigation did not verify".to_string())
    }

    fn navigate_legacy_dialog(
        dialog_hwnd: HWND,
        handles: &RawDialogHandles,
        plan: &NavigationPlan,
        require_verified_switch: bool,
        prober: &dyn SafePathProber,
    ) -> Result<(), String> {
        let Some(edit) = handles.file_name_edit.filter(|&h| !is_edit_readonly(h)).or_else(|| find_path_edit_control(dialog_hwnd)) else {
            return Err("legacy path edit control not found".to_string());
        };
        if handles.snapshot.is_installer_or_wizard {
            if !set_window_text_timeout(edit, &plan.target_folder, DIALOG_CROSS_PROCESS_TIMEOUT_MS) {
                return Err("failed to write installer edit text".to_string());
            }
            let _ = notify_edit_change(edit);
            return Ok(());
        }

        let mut dir_with_slash = plan.target_folder.clone();
        if !dir_with_slash.ends_with(['\\', '/']) {
            dir_with_slash.push('\\');
        }
        let raw_old_len = send_message_timeout_raw(edit, WM_GETTEXTLENGTH, WPARAM(0), LPARAM(0), DIALOG_CROSS_PROCESS_TIMEOUT_MS).unwrap_or(0);
        let old_text = if raw_old_len > 0 {
            get_window_text_timeout(edit, ((raw_old_len as usize) + 2).min(32_768), DIALOG_CROSS_PROCESS_TIMEOUT_MS)
        } else {
            String::new()
        };
        let mut tb = handles.address_toolbar;
        let before_folder = get_current_dialog_folder_fast(dialog_hwnd, &mut tb, prober);

        if !set_window_text_timeout(edit, &dir_with_slash, DIALOG_CROSS_PROCESS_TIMEOUT_MS) {
            return Err("failed to write directory with trailing backslash".to_string());
        }
        let _ = notify_edit_change(edit);

        let ok_btn = handles.ok_button.or_else(|| unsafe { GetDlgItem(Some(dialog_hwnd), CTRL_ID_OK).ok() });
        let ok_lp = ok_btn.map_or(0, |h| h.0 as isize);
        if !post_msg(dialog_hwnd, WM_COMMAND, make_wparam(CTRL_ID_OK, BN_CLICKED), LPARAM(ok_lp))
            && let Some(btn) = ok_btn
        {
            let _ = post_msg(btn, BM_CLICK, WPARAM(0), LPARAM(0));
        }

        let mut switched = false;
        let mut sent_return = false;
        for step in 0..12 {
            thread::sleep(Duration::from_millis(DIALOG_NAV_VERIFY_STEP_MS));
            if !is_win(dialog_hwnd) {
                return Err("dialog closed unexpectedly during legacy navigation".to_string());
            }
            let cur_folder = get_current_dialog_folder_fast(dialog_hwnd, &mut tb, prober);
            if !cur_folder.is_empty()
                && (paths_equal_ignore_case(&cur_folder, &plan.target_folder)
                    || (!before_folder.is_empty() && !paths_equal_ignore_case(&cur_folder, &before_folder)))
            {
                switched = true;
                break;
            }
            if !require_verified_switch {
                let cur_edit = get_window_text_timeout(edit, dir_with_slash.len() + 64, DIALOG_CROSS_PROCESS_TIMEOUT_MS);
                if !cur_edit.eq_ignore_ascii_case(&dir_with_slash) {
                    switched = true;
                    break;
                }
            }
            if step == 4 && !sent_return {
                sent_return = true;
                post_return_key_to_hwnd(edit, false);
            }
        }
        if !switched && require_verified_switch && is_win(dialog_hwnd) {
            let fallback_cur = uia_get_address_bar_path(dialog_hwnd, prober);
            if !fallback_cur.is_empty()
                && (paths_equal_ignore_case(&fallback_cur, &plan.target_folder)
                    || (!before_folder.is_empty() && !paths_equal_ignore_case(&fallback_cur, &before_folder)))
            {
                switched = true;
            }
        }
        if !is_win(dialog_hwnd) {
            return Err("dialog destroyed during navigation".to_string());
        }

        // 无损恢复原文件名或填充搜索选中文件名
        if let Some(ref fname) = plan.fill_file_name {
            fill_post_navigation_file_name(dialog_hwnd, handles, fname, plan.confirm_open);
        } else if should_restore_original_filename_in_legacy_nav(plan, require_verified_switch)
            && is_win(edit)
            && set_window_text_timeout(edit, &old_text, DIALOG_CROSS_PROCESS_TIMEOUT_MS)
        {
            let _ = notify_edit_change(edit);
        }

        if require_verified_switch && !switched {
            Err("legacy filename box fallback did not verify directory switch".to_string())
        } else {
            Ok(())
        }
    }

    pub(super) fn detect_non_standard_candidate_win32(
        dialog_hwnd: usize,
    ) -> Option<(NonStandardDialogKind, bool)> {
        let dlg = hwnd_from_usize(dialog_hwnd);
        if !is_win(dlg) {
            return None;
        }
        let cls = get_class_name(dlg);
        let proc_name = get_process_name_from_window(dlg);
        let kind = classify_non_standard_dialog_candidate(&cls, &proc_name, true);
        (kind != NonStandardDialogKind::None)
            .then(|| (kind, is_wps_office_process_name(&proc_name)))
    }

    pub(super) fn execute_plan_win32(
        dialog_hwnd: usize,
        plan: &NavigationPlan,
        prober: &dyn SafePathProber,
    ) -> Result<(), String> {
        let dlg = hwnd_from_usize(dialog_hwnd);
        if dlg.0.is_null() || !unsafe { IsWindow(Some(dlg)).as_bool() } {
            return Err("target dialog window is no longer valid".to_string());
        }

        match plan.strategy {
            NavigationStrategy::NonStandardUiaAddressBar
            | NavigationStrategy::NonStandardUiaFileNameEdit => {
                let kind = if get_class_name(dlg) == "SunAwtDialog" {
                    NonStandardDialogKind::JetBrainsFileDialog
                } else {
                    NonStandardDialogKind::QtFileDialog
                };
                return navigate_non_standard_uia(dlg, kind, plan, prober);
            }
            NavigationStrategy::Unsupported => {
                return Err(format!("unsupported navigation: {}", plan.reason));
            }
            _ => {}
        }

        let handles = inspect_standard_handles(dialog_hwnd, true)
            .ok_or_else(|| "failed to inspect standard dialog window".to_string())?;

        match plan.strategy {
            NavigationStrategy::ModernAddressBar => {
                navigate_modern_dialog(dlg, &handles, plan, prober)
            }
            NavigationStrategy::ModernFileNameFallback => {
                navigate_legacy_dialog(dlg, &handles, plan, true, prober)
            }
            NavigationStrategy::LegacyFileNameEdit => {
                navigate_legacy_dialog(dlg, &handles, plan, false, prober)
            }
            NavigationStrategy::BrowseForFolderTree => {
                let edit = handles
                    .file_name_edit
                    .or_else(|| find_path_edit_control(dlg))
                    .ok_or_else(|| "BrowseForFolder has no editable path control".to_string())?;
                if !set_window_text_timeout(edit, &plan.target_folder, DIALOG_CROSS_PROCESS_TIMEOUT_MS) {
                    return Err("BrowseForFolder WM_SETTEXT failed".to_string());
                }
                let _ = notify_edit_change(edit);
                Ok(())
            }
            NavigationStrategy::CustomExtractPathEdit => {
                let edit = handles
                    .custom_path_edit
                    .filter(|&h| !is_edit_readonly(h))
                    .or_else(|| find_custom_extract_path_edit_control(dlg))
                    .or(handles.file_name_edit)
                    .or_else(|| find_path_edit_control(dlg))
                    .ok_or_else(|| "CustomExtractPathDialog target edit not found".to_string())?;
                // 严格非提交模式：绝不发送 IDOK / 回车自动触发解压
                if !set_window_text_timeout(edit, &plan.target_folder, DIALOG_CROSS_PROCESS_TIMEOUT_MS) {
                    return Err("CustomExtractPathDialog WM_SETTEXT failed".to_string());
                }
                if let Some(edit_parent) = notify_edit_change(edit)
                    && is_combo_box_class(edit_parent)
                {
                    let notify_target = unsafe { GetParent(edit_parent) }.ok().filter(|h| is_win(*h)).unwrap_or(dlg);
                    let combo_id = unsafe { GetDlgCtrlID(edit_parent) };
                    let _ = send_message_timeout_raw(
                        notify_target,
                        WM_COMMAND,
                        make_wparam(combo_id, MAKEWORD_CB_NOTIFY),
                        LPARAM(edit_parent.0 as isize),
                        DIALOG_CROSS_PROCESS_TIMEOUT_MS,
                    );
                }
                t3k_debug!("CustomExtractPathDialog 已安全更新路径（未触发解压提交）");
                Ok(())
            }
            _ => unreachable!(),
        }
    }
}

/// 判断旧版文件名框路径在导航结束后是否应无损恢复原文件名文本。
///
/// 当未指定搜索结果填充文件名（`fill_file_name.is_none()`）且处于：
/// - 策略显式要求恢复（`restore_original_filename`）；或
/// - `ModernIFileDialog` Channel 1/2 降级到 Channel 3 (`1152` 尾斜杠回退：`ModernAddressBar` / `require_verified_switch`)；
///
/// 满足上述任一条件时，必须无损恢复用户在 Edit `1152` 中的原始文件名。
#[inline]
pub fn should_restore_original_filename_in_legacy_nav(
    plan: &NavigationPlan,
    require_verified_switch: bool,
) -> bool {
    plan.fill_file_name.is_none()
        && (plan.restore_original_filename
            || plan.strategy == NavigationStrategy::ModernAddressBar
            || require_verified_switch)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    use crate::policy::DialogMode;

    #[test]
    fn modern_channel3_fallback_always_restores_original_filename() {
        let modern_plan = NavigationPlan {
            strategy: NavigationStrategy::ModernAddressBar,
            target_folder: r"D:\Target".to_string(),
            fill_file_name: None,
            confirm_open: false,
            activate_wps_breadcrumb_first: false,
            restore_original_filename: false,
            reason: String::new(),
        };
        assert!(should_restore_original_filename_in_legacy_nav(&modern_plan, true));
        assert!(should_restore_original_filename_in_legacy_nav(&modern_plan, false));

        let legacy_no_restore = NavigationPlan {
            strategy: NavigationStrategy::LegacyFileNameEdit,
            restore_original_filename: false,
            ..modern_plan.clone()
        };
        assert!(!should_restore_original_filename_in_legacy_nav(&legacy_no_restore, false));
        assert!(should_restore_original_filename_in_legacy_nav(&legacy_no_restore, true));

        let fill_search_plan = NavigationPlan {
            fill_file_name: Some("picked.txt".to_string()),
            restore_original_filename: true,
            ..modern_plan
        };
        assert!(!should_restore_original_filename_in_legacy_nav(&fill_search_plan, true));
    }

    #[test]
    fn normalize_compare_path_and_heavy_pruning_behave_consistently() {
        assert_eq!(normalize_compare_path("D:/Work/Repo///"), r"D:\Work\Repo");
        assert_eq!(normalize_compare_path("C:"), r"C:\");
        assert!(paths_equal_ignore_case(r"D:\Work\Repo\", r"d:/work/repo"));
        assert!(is_heavy_pruned_uia_control_type_id(50008)); // List
        assert!(is_heavy_pruned_uia_control_type_id(50023)); // Tree
        assert!(is_heavy_pruned_uia_control_type_id(50028)); // DataGrid
        assert!(!is_heavy_pruned_uia_control_type_id(50004)); // Edit
    }

    #[cfg(windows)]
    #[test]
    fn win32_backend_handles_real_hwnd_on_dedicated_pumped_thread() {
        use std::sync::mpsc;
        use windows::Win32::Foundation::HINSTANCE;
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, DispatchMessageW, HMENU, MSG, PM_REMOVE,
            PeekMessageW, PostQuitMessage, TranslateMessage, WINDOW_EX_STYLE, WS_CHILD, WS_POPUP,
        };
        use windows::core::PCWSTR;

        let (tx, rx) = mpsc::channel();
        let handle = std::thread::Builder::new()
            .name("t3k-dialog-hwnd-test".to_string())
            .spawn(move || {
                let cls_name: Vec<u16> = "#32770\0".encode_utf16().collect();
                let hinst = unsafe { GetModuleHandleW(PCWSTR::null()) }.map(|m| HINSTANCE(m.0)).unwrap_or_default();
                let title: Vec<u16> = "Save As\0".encode_utf16().collect();
                let dlg = unsafe {
                    CreateWindowExW(
                        WINDOW_EX_STYLE(0), PCWSTR(cls_name.as_ptr()), PCWSTR(title.as_ptr()), WS_POPUP,
                        0, 0, 480, 320, None, None, Some(hinst), None,
                    )
                };
                if let Ok(dlg_hwnd) = dlg {
                    let edit_cls: Vec<u16> = "Edit\0".encode_utf16().collect();
                    let btn_cls: Vec<u16> = "Button\0".encode_utf16().collect();
                    let btn_txt: Vec<u16> = "Save\0".encode_utf16().collect();
                    let init_file: Vec<u16> = "draft.txt\0".encode_utf16().collect();
                    let _ = unsafe {
                        CreateWindowExW(
                            WINDOW_EX_STYLE(0), PCWSTR(edit_cls.as_ptr()), PCWSTR(init_file.as_ptr()), WS_CHILD,
                            10, 240, 300, 24, Some(dlg_hwnd), Some(HMENU(std::ptr::without_provenance_mut(1152))), Some(hinst), None,
                        )
                    };
                    let _ = unsafe {
                        CreateWindowExW(
                            WINDOW_EX_STYLE(0), PCWSTR(btn_cls.as_ptr()), PCWSTR(btn_txt.as_ptr()), WS_CHILD,
                            340, 240, 80, 28, Some(dlg_hwnd), Some(HMENU(std::ptr::without_provenance_mut(1))), Some(hinst), None,
                        )
                    };
                    let mut msg = MSG::default();
                    while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() } {
                        let _ = unsafe { TranslateMessage(&msg) };
                        unsafe { DispatchMessageW(&msg) };
                    }
                    let snap = Win32DialogNavigationBackend::new().inspect_standard_window(dlg_hwnd.0 as usize);
                    let _ = tx.send(snap);
                    let _ = unsafe { DestroyWindow(dlg_hwnd) };
                } else {
                    let _ = tx.send(None);
                }
                unsafe { PostQuitMessage(0) };
            })
            .expect("spawn dedicated HWND test thread");

        let snap = rx.recv_timeout(Duration::from_secs(5)).expect("HWND test timed out").expect("inspect_standard_window should return Some");
        assert_eq!(snap.architecture, DialogArchitecture::ClassicOpenFileName);
        assert_eq!(snap.mode, DialogMode::SaveFile);
        assert!(snap.has_file_name_edit);
        handle.join().expect("join dedicated HWND test thread");
    }

    #[cfg(windows)]
    #[test]
    fn modern_channel3_fallback_restores_edit_1152_on_real_hwnd() {
        use std::sync::{
            atomic::{AtomicBool, Ordering},
            mpsc,
        };
        use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, WPARAM};
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, DispatchMessageW, GetDlgItem, GetWindowTextW, HMENU,
            MSG, PM_REMOVE, PeekMessageW, PostQuitMessage, TranslateMessage, WINDOW_EX_STYLE,
            WS_CHILD, WS_POPUP,
        };
        use windows::core::PCWSTR;

        let stop = Arc::new(AtomicBool::new(false));
        let stop_pump = Arc::clone(&stop);
        let (ready_tx, ready_rx) = mpsc::channel::<usize>();
        let (text_tx, text_rx) = mpsc::channel::<String>();

        let handle = std::thread::Builder::new()
            .name("t3k-dialog-ch3-restore".to_string())
            .spawn(move || {
                let cls_name: Vec<u16> = "#32770\0".encode_utf16().collect();
                let hinst = unsafe { GetModuleHandleW(PCWSTR::null()) }.map(|m| HINSTANCE(m.0)).unwrap_or_default();
                let title: Vec<u16> = "Save As\0".encode_utf16().collect();
                let dlg = unsafe {
                    CreateWindowExW(
                        WINDOW_EX_STYLE(0), PCWSTR(cls_name.as_ptr()), PCWSTR(title.as_ptr()), WS_POPUP,
                        0, 0, 480, 320, None, None, Some(hinst), None,
                    )
                };
                if let Ok(dlg_hwnd) = dlg {
                    let edit_cls: Vec<u16> = "Edit\0".encode_utf16().collect();
                    let btn_cls: Vec<u16> = "Button\0".encode_utf16().collect();
                    let btn_txt: Vec<u16> = "Save\0".encode_utf16().collect();
                    let init_file: Vec<u16> = "keep_me_draft.docx\0".encode_utf16().collect();
                    let _ = unsafe {
                        CreateWindowExW(
                            WINDOW_EX_STYLE(0), PCWSTR(edit_cls.as_ptr()), PCWSTR(init_file.as_ptr()), WS_CHILD,
                            10, 240, 300, 24, Some(dlg_hwnd), Some(HMENU(std::ptr::without_provenance_mut(1152))), Some(hinst), None,
                        )
                    };
                    let _ = unsafe {
                        CreateWindowExW(
                            WINDOW_EX_STYLE(0), PCWSTR(btn_cls.as_ptr()), PCWSTR(btn_txt.as_ptr()), WS_CHILD,
                            340, 240, 80, 28, Some(dlg_hwnd), Some(HMENU(std::ptr::without_provenance_mut(1))), Some(hinst), None,
                        )
                    };
                    let _ = ready_tx.send(dlg_hwnd.0 as usize);
                    while !stop_pump.load(Ordering::Acquire) {
                        let mut msg = MSG::default();
                        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() } {
                            let _ = unsafe { TranslateMessage(&msg) };
                            unsafe { DispatchMessageW(&msg) };
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    let restored = unsafe { GetDlgItem(Some(dlg_hwnd), 1152) }
                        .map(|edit_h: HWND| {
                            let mut buf = [0u16; 128];
                            let n = unsafe { GetWindowTextW(edit_h, &mut buf) };
                            if n > 0 {
                                String::from_utf16_lossy(&buf[..n as usize])
                            } else {
                                String::new()
                            }
                        })
                        .unwrap_or_default();
                    let _ = (WPARAM(0), LPARAM(0));
                    let _ = text_tx.send(restored);
                    let _ = unsafe { DestroyWindow(dlg_hwnd) };
                } else {
                    let _ = ready_tx.send(0);
                    let _ = text_tx.send(String::new());
                }
                unsafe { PostQuitMessage(0) };
            })
            .expect("spawn Channel 3 restore pump thread");

        let dlg_usize = ready_rx.recv_timeout(Duration::from_secs(5)).expect("Channel 3 HWND ready timeout");
        assert_ne!(dlg_usize, 0);

        let plan = NavigationPlan {
            strategy: NavigationStrategy::ModernAddressBar,
            target_folder: r"C:\Windows".to_string(),
            fill_file_name: None,
            confirm_open: false,
            activate_wps_breadcrumb_first: false,
            restore_original_filename: false,
            reason: String::new(),
        };
        // 无 Edit 41477 / Breadcrumb 时走 Channel 3 (Edit 1152 尾斜杠回退)，即使未验证切目录也必须无损恢复原文件名
        let _ = Win32DialogNavigationBackend::new().execute_plan(dlg_usize, &plan);
        stop.store(true, Ordering::Release);

        let final_edit_text = text_rx.recv_timeout(Duration::from_secs(5)).expect("Channel 3 text recv timeout");
        assert_eq!(final_edit_text, "keep_me_draft.docx");
        handle.join().expect("join Channel 3 restore pump thread");
    }
}
