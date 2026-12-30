//! QuickLook Win32 底层适配器实现子模块（焦点双检、跨进程 ListView、UIA 浅层文本、
//! Win11 多标签 Explorer、酷呆防串台、360 桌面、#32770、TotalCmd 活动面板、XYplorer）。

#![cfg(windows)]

use std::ffi::c_void;

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::Com::{
    CLSCTX_ALL, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IServiceProvider,
};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_ACCESS_RIGHTS};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationSelectionPattern,
    IUIAutomationValuePattern, TreeScope_Descendants, TreeScope_Subtree,
    UIA_AutomationIdPropertyId, UIA_ControlTypePropertyId, UIA_DataGridControlTypeId,
    UIA_DataItemControlTypeId, UIA_ListControlTypeId, UIA_ListItemControlTypeId,
    UIA_SelectionPatternId, UIA_TextControlTypeId, UIA_TreeControlTypeId,
    UIA_TreeItemControlTypeId, UIA_ValuePatternId,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures,
    FOLDERID_Profile, FOLDERID_PublicDesktop, FOLDERID_Videos, IShellBrowser, IShellItemArray,
    IShellWindows, IWebBrowserApp, KNOWN_FOLDER_FLAG, SHGetKnownFolderIDList, SHGetKnownFolderPath,
    SHGetNameFromIDList, SID_STopLevelBrowser, SIGDN_FILESYSPATH, SIGDN_NORMALDISPLAY,
    SVGIO_SELECTION, SWC_DESKTOP, SWFO_NEEDDISPATCH, ShellWindows,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, FindWindowExW, FindWindowW, GA_ROOT, GUITHREADINFO, GWL_STYLE, GetAncestor,
    GetDlgCtrlID, GetDlgItem, GetForegroundWindow, GetGUIThreadInfo, GetParent, GetWindowLongPtrW,
    GetWindowRect, GetWindowThreadProcessId, IsChild, IsIconic, IsWindow, IsWindowVisible,
    SMTO_ABORTIFHUNG, SMTO_BLOCK, SendMessageTimeoutW,
};
use windows::core::{BOOL, BSTR, GUID, Interface, PCWSTR};

use crate::constants::{
    CTRL_ID_ADDRESS_EDIT, CTRL_ID_FILE_NAME_COMBO, CTRL_ID_FILE_NAME_EDIT, CTRL_ID_LOOK_IN_COMBO,
};
use crate::file_manager::{CoreFileManagerKind, FileManagerAdapterRegistry};
use crate::policy::{FileManagerKind, extract_directory_from_file_manager_text};
use crate::tracker::SafePathProber;
use crate::win32_tracker::win32_shared::{
    exchange_xyplorer_script_with_placeholder, find_active_shell_tab_hwnd, get_class_name,
    get_process_name_from_window, query_arke_window_state, read_window_text_bounded,
    run_dopusrt_info_xml, to_wide_nul,
};
use crate::win32_tracker::{
    build_xyplorer_selected_items_script, parse_dopus_listsel_xml, parse_dopus_paths_xml,
};

use super::guards::{
    DialogKnownFolderKind, does_absolute_path_match_focused_item, evaluate_dopus_fast_path,
    evaluate_file_dialog_fast_path, evaluate_totalcmd_fast_path, evaluate_xyplorer_fast_path,
    is_blocking_caret_window, is_coodesker_window, is_desktop360_window,
    is_explorer_list_focus_class, is_text_input_control_class, is_valid_single_dialog_item_name,
    match_dialog_known_folder_alias, select_best_dialog_item_name, strip_dialog_breadcrumb_prefix,
};
use super::{
    QuickLookAdapterSettings, QuickLookResolveResult, QuickLookResolveStatus,
    clean_quoted_path_token, decode_xyplorer_reply_bytes, is_uia_text_input_control,
    normalize_abs_fs_path, parse_dialog_breadcrumb_directory, parse_one_commander_item_name,
    parse_total_commander_item_name, parse_xyplorer_selected_items_reply, path_exists_safe,
    resolve_item_in_candidate_dirs,
};

const LB_GETCURSEL_MSG: u32 = 0x0188;
const LB_GETTEXT_MSG: u32 = 0x0189;
const LB_GETTEXTLEN_MSG: u32 = 0x018A;
const LBS_OWNERDRAWFIXED_BIT: isize = 0x0010;
const LBS_OWNERDRAWVARIABLE_BIT: isize = 0x0020;
const LBS_HASSTRINGS_BIT: isize = 0x0040;
const GUI_INMENUMODE_MASK: u32 = 0x0000_0004 | 0x0000_0010 | 0x0000_0008;

const LVM_GETNEXTITEM_MSG: u32 = 0x100C;
const LVM_GETITEMTEXTW_MSG: u32 = 0x1073;
const LVNI_FOCUSED_BIT: isize = 0x0001;
const LVNI_SELECTED_BIT: isize = 0x0002;
const LVIF_TEXT_BIT: u32 = 0x0001;
const MEM_COMMIT_RESERVE: u32 = 0x0000_3000;
const MEM_RELEASE_FLAG: u32 = 0x0000_8000;
const PAGE_READWRITE_FLAG: u32 = 0x0004;
const PROCESS_VM_RW_OP_QUERY: u32 = 0x0008 | 0x0010 | 0x0020 | 0x1000;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn IsWow64Process(hprocess: *mut c_void, wow64process: *mut i32) -> i32;
    fn VirtualAllocEx(
        hprocess: *mut c_void,
        lpaddress: *const c_void,
        dwsize: usize,
        flallocationtype: u32,
        flprotect: u32,
    ) -> *mut c_void;
    fn VirtualFreeEx(
        hprocess: *mut c_void,
        lpaddress: *mut c_void,
        dwsize: usize,
        dwfreetype: u32,
    ) -> i32;
    fn WriteProcessMemory(
        hprocess: *mut c_void,
        lpbaseaddress: *mut c_void,
        lpbuffer: *const c_void,
        nsize: usize,
        lpnumberofbyteswritten: *mut usize,
    ) -> i32;
    fn ReadProcessMemory(
        hprocess: *mut c_void,
        lpbaseaddress: *const c_void,
        lpbuffer: *mut c_void,
        nsize: usize,
        lpnumberofbytesread: *mut usize,
    ) -> i32;
}

#[repr(C)]
struct LvItemW32 {
    mask: u32,
    i_item: i32,
    i_sub_item: i32,
    state: u32,
    state_mask: u32,
    psz_text: u32,
    cch_text_max: i32,
    i_image: i32,
    l_param: i32,
    i_indent: i32,
    i_group_id: i32,
    c_columns: u32,
    pu_columns: u32,
    pi_col_fmt: u32,
    i_group: i32,
}

#[repr(C)]
struct LvItemW64 {
    mask: u32,
    i_item: i32,
    i_sub_item: i32,
    state: u32,
    state_mask: u32,
    _pad0: u32,
    psz_text: u64,
    cch_text_max: i32,
    i_image: i32,
    l_param: i64,
    i_indent: i32,
    i_group_id: i32,
    c_columns: u32,
    _pad1: u32,
    pu_columns: u64,
    pi_col_fmt: u64,
    i_group: i32,
    _pad2: u32,
}

#[inline]
fn bstr_to_string(b: &BSTR) -> String {
    String::from_utf16_lossy(b)
}

struct ScopedSta(bool);
impl ScopedSta {
    fn new() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        Self(hr.is_ok())
    }
}
impl Drop for ScopedSta {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

/// 跨进程安全读取 `SysListView32` 焦点/选中项文本（兼容 32/64 位 `LVITEMW` 布局）。
fn read_listview_focused_text_cross_process(lv_hwnd: HWND) -> Option<String> {
    if lv_hwnd.0.is_null() || !unsafe { IsWindow(Some(lv_hwnd)).as_bool() } {
        return None;
    }
    let query_idx = |flags: isize| -> Option<i32> {
        let mut res = 0usize;
        let ok = unsafe {
            SendMessageTimeoutW(
                lv_hwnd,
                LVM_GETNEXTITEM_MSG,
                WPARAM(usize::MAX),
                LPARAM(flags),
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                60,
                Some(&mut res),
            )
        };
        if ok.0 == 0 {
            return None;
        }
        let idx = res as isize;
        if idx >= 0 { Some(idx as i32) } else { None }
    };

    let idx = query_idx(LVNI_FOCUSED_BIT | LVNI_SELECTED_BIT)
        .or_else(|| query_idx(LVNI_SELECTED_BIT))
        .or_else(|| query_idx(LVNI_FOCUSED_BIT))?;

    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(lv_hwnd, Some(&mut pid));
    }
    if pid == 0 {
        return None;
    }

    const MAX_CHARS: usize = 512;
    if pid == std::process::id() {
        let mut buf = [0u16; MAX_CHARS];
        let mut lvi = LvItemW64 {
            mask: LVIF_TEXT_BIT,
            i_item: idx,
            i_sub_item: 0,
            state: 0,
            state_mask: 0,
            _pad0: 0,
            psz_text: buf.as_mut_ptr() as usize as u64,
            cch_text_max: MAX_CHARS as i32,
            i_image: 0,
            l_param: 0,
            i_indent: 0,
            i_group_id: 0,
            c_columns: 0,
            _pad1: 0,
            pu_columns: 0,
            pi_col_fmt: 0,
            i_group: 0,
            _pad2: 0,
        };
        let mut ignored = 0usize;
        let ok = unsafe {
            SendMessageTimeoutW(
                lv_hwnd,
                LVM_GETITEMTEXTW_MSG,
                WPARAM(idx as usize),
                LPARAM(&mut lvi as *mut _ as isize),
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                60,
                Some(&mut ignored),
            )
        };
        if ok.0 == 0 {
            return None;
        }
        let nul = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let s = String::from_utf16_lossy(&buf[..nul]);
        return if s.is_empty() { None } else { Some(s) };
    }

    let proc_h = unsafe { OpenProcess(PROCESS_ACCESS_RIGHTS(PROCESS_VM_RW_OP_QUERY), false, pid) }
        .ok()?;
    struct ProcGuard(windows::Win32::Foundation::HANDLE);
    impl Drop for ProcGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
    let _pg = ProcGuard(proc_h);

    let mut is_wow64 = 0i32;
    let target32 = if cfg!(target_pointer_width = "64") {
        unsafe { IsWow64Process(proc_h.0, &mut is_wow64) != 0 && is_wow64 != 0 }
    } else {
        true
    };

    const TEXT_OFFSET: usize = 128;
    let total_size = TEXT_OFFSET + MAX_CHARS * std::mem::size_of::<u16>();
    let remote = unsafe {
        VirtualAllocEx(
            proc_h.0,
            std::ptr::null(),
            total_size,
            MEM_COMMIT_RESERVE,
            PAGE_READWRITE_FLAG,
        )
    };
    if remote.is_null() {
        return None;
    }
    struct RemoteGuard {
        proc: *mut c_void,
        addr: *mut c_void,
    }
    impl Drop for RemoteGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = VirtualFreeEx(self.proc, self.addr, 0, MEM_RELEASE_FLAG);
            }
        }
    }
    let _rg = RemoteGuard {
        proc: proc_h.0,
        addr: remote,
    };

    let remote_text_addr = (remote as usize).wrapping_add(TEXT_OFFSET);
    let mut written = 0usize;
    let write_ok = if target32 {
        if remote_text_addr > u32::MAX as usize {
            return None;
        }
        let lvi32 = LvItemW32 {
            mask: LVIF_TEXT_BIT,
            i_item: idx,
            i_sub_item: 0,
            state: 0,
            state_mask: 0,
            psz_text: remote_text_addr as u32,
            cch_text_max: MAX_CHARS as i32,
            i_image: 0,
            l_param: 0,
            i_indent: 0,
            i_group_id: 0,
            c_columns: 0,
            pu_columns: 0,
            pi_col_fmt: 0,
            i_group: 0,
        };
        unsafe {
            WriteProcessMemory(
                proc_h.0,
                remote,
                (&lvi32 as *const LvItemW32).cast::<c_void>(),
                std::mem::size_of::<LvItemW32>(),
                &mut written,
            ) != 0
                && written == std::mem::size_of::<LvItemW32>()
        }
    } else {
        let lvi64 = LvItemW64 {
            mask: LVIF_TEXT_BIT,
            i_item: idx,
            i_sub_item: 0,
            state: 0,
            state_mask: 0,
            _pad0: 0,
            psz_text: remote_text_addr as u64,
            cch_text_max: MAX_CHARS as i32,
            i_image: 0,
            l_param: 0,
            i_indent: 0,
            i_group_id: 0,
            c_columns: 0,
            _pad1: 0,
            pu_columns: 0,
            pi_col_fmt: 0,
            i_group: 0,
            _pad2: 0,
        };
        unsafe {
            WriteProcessMemory(
                proc_h.0,
                remote,
                (&lvi64 as *const LvItemW64).cast::<c_void>(),
                std::mem::size_of::<LvItemW64>(),
                &mut written,
            ) != 0
                && written == std::mem::size_of::<LvItemW64>()
        }
    };
    if !write_ok {
        return None;
    }

    let mut msg_res = 0usize;
    let sent = unsafe {
        SendMessageTimeoutW(
            lv_hwnd,
            LVM_GETITEMTEXTW_MSG,
            WPARAM(idx as usize),
            LPARAM(remote as isize),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            60,
            Some(&mut msg_res),
        )
    };
    if sent.0 == 0 {
        return None;
    }

    let mut local_buf = [0u16; MAX_CHARS];
    let mut read_bytes = 0usize;
    let read_ok = unsafe {
        ReadProcessMemory(
            proc_h.0,
            remote_text_addr as *const c_void,
            local_buf.as_mut_ptr().cast::<c_void>(),
            MAX_CHARS * std::mem::size_of::<u16>(),
            &mut read_bytes,
        )
    };
    if read_ok == 0 || read_bytes < 2 {
        return None;
    }
    local_buf[MAX_CHARS - 1] = 0;
    let nul = local_buf
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(local_buf.len());
    let s = String::from_utf16_lossy(&local_buf[..nul]);
    if s.is_empty() { None } else { Some(s) }
}

fn has_coodesker_desktop_child_layers(host_hwnd: HWND) -> bool {
    if host_hwnd.0.is_null() || !unsafe { IsWindow(Some(host_hwnd)).as_bool() } {
        return false;
    }
    let find_child = |parent: HWND, cls: &str| -> Option<HWND> {
        let w = to_wide_nul(cls);
        unsafe { FindWindowExW(Some(parent), None, PCWSTR(w.as_ptr()), PCWSTR::null()) }
            .ok()
            .filter(|h| !h.0.is_null())
    };
    if find_child(host_hwnd, "_cls_desk_").is_some()
        || find_child(host_hwnd, "_cls_shellbrowser_").is_some()
    {
        return true;
    }
    let Some(def_view) = find_child(host_hwnd, "SHELLDLL_DefView") else {
        return false;
    };
    if find_child(def_view, "_cls_desk_").is_some()
        || find_child(def_view, "_cls_shellbrowser_").is_some()
    {
        return true;
    }
    if let Some(lv) = find_child(def_view, "SysListView32")
        && (find_child(lv, "_cls_shellbrowser_").is_some()
            || find_child(lv, "_cls_desk_").is_some())
    {
        return true;
    }
    false
}

/// 检测 Windows 桌面 (`Progman` / `WorkerW`) 是否已被酷呆桌面 (`_cls_desk_` / `_cls_shellbrowser_`) 接管。
pub(crate) fn is_desktop_taken_over_by_coodesker(fg_root: HWND) -> bool {
    if has_coodesker_desktop_child_layers(fg_root) {
        return true;
    }
    let progman_w = to_wide_nul("Progman");
    if let Ok(progman) = unsafe { FindWindowW(PCWSTR(progman_w.as_ptr()), PCWSTR::null()) }
        && !progman.0.is_null()
        && progman != fg_root
        && has_coodesker_desktop_child_layers(progman)
    {
        return true;
    }
    let worker_w = to_wide_nul("WorkerW");
    let def_view_w = to_wide_nul("SHELLDLL_DefView");
    let mut prev = HWND::default();
    for _ in 0..16 {
        let Ok(worker) = (unsafe {
            FindWindowExW(
                None,
                if prev.0.is_null() { None } else { Some(prev) },
                PCWSTR(worker_w.as_ptr()),
                PCWSTR::null(),
            )
        }) else {
            break;
        };
        if worker.0.is_null() {
            break;
        }
        prev = worker;
        if worker == fg_root {
            continue;
        }
        let has_def_view = unsafe {
            FindWindowExW(Some(worker), None, PCWSTR(def_view_w.as_ptr()), PCWSTR::null())
        }
        .ok()
        .is_some_and(|h| !h.0.is_null());
        if has_def_view {
            return has_coodesker_desktop_child_layers(worker);
        }
    }
    false
}

fn is_hwnd_or_ancestor_coodesker_layer(candidate: HWND, stop_root: HWND) -> bool {
    let mut cur = candidate;
    for _ in 0..6 {
        if cur.0.is_null() || !unsafe { IsWindow(Some(cur)).as_bool() } {
            break;
        }
        let cls = get_class_name(cur);
        let proc = get_process_name_from_window(cur);
        if is_coodesker_window(&cls, &proc) {
            return true;
        }
        if cur == stop_root {
            break;
        }
        let Ok(parent) = (unsafe { GetParent(cur) }) else {
            break;
        };
        cur = parent;
    }
    false
}

fn is_hwnd_or_ancestor_desktop360_layer(candidate: HWND, stop_root: HWND) -> bool {
    let mut cur = candidate;
    for _ in 0..6 {
        if cur.0.is_null() || !unsafe { IsWindow(Some(cur)).as_bool() } {
            break;
        }
        let cls = get_class_name(cur);
        let proc = get_process_name_from_window(cur);
        if is_desktop360_window(&cls, &proc) {
            return true;
        }
        if cur == stop_root {
            break;
        }
        let Ok(parent) = (unsafe { GetParent(cur) }) else {
            break;
        };
        cur = parent;
    }
    false
}

/// 跨树外焦校验：确保全局线程焦点/激活窗确实归属当前前台树（或桌面/酷呆托管层）。
fn is_hwnd_in_tree_or_desktop_or_coodesker(
    cand: HWND,
    fg_root: HWND,
    root_class: &str,
) -> bool {
    if cand.0.is_null() || !unsafe { IsWindow(Some(cand)).as_bool() } {
        return true;
    }
    if cand == fg_root || unsafe { IsChild(fg_root, cand).as_bool() } {
        return true;
    }
    let cand_root = unsafe { GetAncestor(cand, GA_ROOT) };
    if cand_root == fg_root {
        return true;
    }
    if matches!(root_class, "Progman" | "WorkerW") {
        let cand_root_cls = get_class_name(cand_root);
        if matches!(cand_root_cls.as_str(), "Progman" | "WorkerW") {
            return true;
        }
        if is_hwnd_or_ancestor_coodesker_layer(cand, cand_root)
            || is_hwnd_or_ancestor_desktop360_layer(cand, cand_root)
        {
            return true;
        }
    }
    false
}

/// 检测 Shell 视图下是否存在可见行内重命名 `Edit` 子窗（0 跨进程 `SendMessage`）。
fn has_visible_shell_view_inline_edit(
    scan_root: HWND,
    require_shell_def_view_ancestor: bool,
) -> bool {
    if scan_root.0.is_null() || !unsafe { IsWindow(Some(scan_root)).as_bool() } {
        return false;
    }
    struct Ctx {
        require_def_view: bool,
        scanned: usize,
        found: bool,
    }
    unsafe extern "system" fn cb(child: HWND, lparam: LPARAM) -> BOOL {
        let c = unsafe { &mut *(lparam.0 as *mut Ctx) };
        c.scanned += 1;
        if c.scanned > 160 {
            return BOOL(0);
        }
        if !unsafe { IsWindowVisible(child).as_bool() } {
            return BOOL(1);
        }
        let cls = get_class_name(child);
        let lower = cls.to_ascii_lowercase();
        let is_edit = lower == "edit" || lower.starts_with("richedit");
        if !is_edit {
            return BOOL(1);
        }
        if !c.require_def_view {
            c.found = true;
            return BOOL(0);
        }
        let mut cur = child;
        for _ in 0..6 {
            let Ok(p) = (unsafe { GetParent(cur) }) else {
                break;
            };
            if p.0.is_null() {
                break;
            }
            if get_class_name(p).eq_ignore_ascii_case("SHELLDLL_DefView") {
                c.found = true;
                return BOOL(0);
            }
            cur = p;
        }
        BOOL(1)
    }
    let mut ctx = Ctx {
        require_def_view: require_shell_def_view_ancestor,
        scanned: 0,
        found: false,
    };
    unsafe {
        let _ = EnumChildWindows(
            Some(scan_root),
            Some(cb),
            LPARAM(&mut ctx as *mut _ as isize),
        );
    }
    ctx.found
}

/// 检测给定列表控件的直接子窗中是否存在可见行内重命名编辑框（DOpus / XYplorer / TotalCmd）。
fn has_visible_direct_edit_child_fast(parent_hwnd: HWND) -> bool {
    if parent_hwnd.0.is_null() || !unsafe { IsWindow(Some(parent_hwnd)).as_bool() } {
        return false;
    }
    for edit_cls in ["Edit", "TEdit", "TInplaceEdit", "dopus.inlinerename"] {
        let w = to_wide_nul(edit_cls);
        let mut prev = HWND::default();
        for _ in 0..4 {
            let Ok(child) = (unsafe {
                FindWindowExW(
                    Some(parent_hwnd),
                    if prev.0.is_null() { None } else { Some(prev) },
                    PCWSTR(w.as_ptr()),
                    PCWSTR::null(),
                )
            }) else {
                break;
            };
            if child.0.is_null() {
                break;
            }
            if unsafe { IsWindowVisible(child).as_bool() } {
                return true;
            }
            prev = child;
        }
    }
    false
}

#[derive(Default)]
struct FocusInfo {
    focus_hwnd: Option<HWND>,
    focus_class: String,
    has_caret: bool,
    in_menu_mode: bool,
    blocked_by_input_or_foreign_focus: bool,
}

/// 双检 `fgTid` 与全局 `0` 线程焦点、`hwndCaret` 可见与归属以及跨树外焦屏蔽。
fn collect_focus_info(fg_root: HWND, root_class: &str, check_global_thread: bool) -> FocusInfo {
    let mut info = FocusInfo::default();
    let has_active_caret = |gti: &GUITHREADINFO| -> bool {
        if gti.hwndCaret.0.is_null() || !unsafe { IsWindow(Some(gti.hwndCaret)).as_bool() } {
            return false;
        }
        let visible = unsafe { IsWindowVisible(gti.hwndCaret).as_bool() };
        let has_focus = !gti.hwndFocus.0.is_null();
        let belongs = !has_focus
            || gti.hwndCaret == gti.hwndFocus
            || unsafe { IsChild(gti.hwndFocus, gti.hwndCaret).as_bool() };
        is_blocking_caret_window(true, visible, has_focus, belongs)
    };

    let mut fg_focus: Option<HWND> = None;
    let mut fg_focus_class = String::new();
    let fg_tid = unsafe { GetWindowThreadProcessId(fg_root, None) };
    if fg_tid != 0 {
        let mut fg_gti = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetGUIThreadInfo(fg_tid, &mut fg_gti).is_ok() } {
            info.has_caret = info.has_caret || has_active_caret(&fg_gti);
            info.in_menu_mode = info.in_menu_mode || (fg_gti.flags.0 & GUI_INMENUMODE_MASK) != 0;
            if !fg_gti.hwndFocus.0.is_null() {
                fg_focus = Some(fg_gti.hwndFocus);
                fg_focus_class = get_class_name(fg_gti.hwndFocus);
            }
        }
    }

    let mut global_focus: Option<HWND> = None;
    let mut global_focus_class = String::new();
    if check_global_thread {
        let mut global_gti = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetGUIThreadInfo(0, &mut global_gti).is_ok() } {
            info.has_caret = info.has_caret || has_active_caret(&global_gti);
            info.in_menu_mode =
                info.in_menu_mode || (global_gti.flags.0 & GUI_INMENUMODE_MASK) != 0;
            if !global_gti.hwndFocus.0.is_null() {
                global_focus = Some(global_gti.hwndFocus);
                global_focus_class = get_class_name(global_gti.hwndFocus);
            }
            if !is_hwnd_in_tree_or_desktop_or_coodesker(global_gti.hwndActive, fg_root, root_class)
                || !is_hwnd_in_tree_or_desktop_or_coodesker(
                    global_gti.hwndFocus,
                    fg_root,
                    root_class,
                )
            {
                info.blocked_by_input_or_foreign_focus = true;
            }
        }
    }

    if is_text_input_control_class(&fg_focus_class)
        || is_text_input_control_class(&global_focus_class)
    {
        info.blocked_by_input_or_foreign_focus = true;
    }

    if fg_focus.is_some() {
        info.focus_hwnd = fg_focus;
        info.focus_class = fg_focus_class;
    } else if global_focus.is_some() {
        info.focus_hwnd = global_focus;
        info.focus_class = global_focus_class;
    }
    info
}

fn collect_ancestor_classes(hwnd: HWND, stop_root: HWND) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = hwnd;
    for _ in 0..10 {
        let Ok(p) = (unsafe { GetParent(cur) }) else {
            break;
        };
        if p.0.is_null() || p == stop_root {
            break;
        }
        out.push(get_class_name(p));
        cur = p;
    }
    out
}

#[derive(Default)]
struct FocusedUiaSnap {
    name: String,
    help_text: String,
    value: String,
    control_type: i32,
    is_editable_text_input: bool,
    candidate_labels: Vec<String>,
}

fn push_unique_label(out: &mut Vec<String>, raw: &str) {
    let s = raw.trim();
    if s.is_empty() || out.len() >= 16 {
        return;
    }
    if !out.iter().any(|x| x == s) {
        out.push(s.to_string());
    }
}

/// 收集元素自身属性及其浅层子 `Text` 元素文本（最多 8 项，对齐 `main:QuickLookSelectionProvider.cpp:165-205`）。
fn collect_element_candidate_labels(
    uia: &IUIAutomation,
    elem: &IUIAutomationElement,
    out: &mut Vec<String>,
) {
    if out.len() >= 16 {
        return;
    }
    if let Ok(h) = unsafe { elem.CurrentHelpText() } {
        push_unique_label(out, &bstr_to_string(&h));
    }
    if let Ok(vp) = unsafe { elem.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) }
        && let Ok(v) = unsafe { vp.CurrentValue() }
    {
        push_unique_label(out, &bstr_to_string(&v));
    }
    if let Ok(n) = unsafe { elem.CurrentName() } {
        push_unique_label(out, &bstr_to_string(&n));
    }
    if out.len() >= 16 {
        return;
    }
    let text_var = VARIANT::from(UIA_TextControlTypeId.0);
    if let Ok(text_cond) = unsafe { uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &text_var) }
        && let Ok(texts) = unsafe { elem.FindAll(TreeScope_Subtree, &text_cond) }
    {
        let capped = unsafe { texts.Length() }.unwrap_or(0).min(8);
        for i in 0..capped {
            if out.len() >= 16 {
                break;
            }
            if let Ok(child) = unsafe { texts.GetElement(i) }
                && let Ok(cn) = unsafe { child.CurrentName() }
            {
                push_unique_label(out, &bstr_to_string(&cn));
            }
        }
    }
}

/// 查询当前唯一 UIA 焦点元素及其浅层 `Text` 子节点与向上 2 层 `ListItem`/`DataItem`/`TreeItem` 父项。
fn query_focused_uia_snapshot(expand_candidates: bool) -> FocusedUiaSnap {
    let mut snap = FocusedUiaSnap::default();
    let _sta = ScopedSta::new();
    let Ok(uia) =
        (unsafe { CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER) })
    else {
        return snap;
    };
    let Ok(focused) = (unsafe { uia.GetFocusedElement() }) else {
        return snap;
    };

    snap.control_type = unsafe { focused.CurrentControlType() }
        .map(|c| c.0)
        .unwrap_or(0);
    let mut has_editable_val = false;
    if let Ok(vp) =
        unsafe { focused.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) }
    {
        if unsafe { vp.CurrentIsReadOnly() }
            .map(|b| !b.as_bool())
            .unwrap_or(false)
        {
            has_editable_val = true;
        }
        if let Ok(v) = unsafe { vp.CurrentValue() } {
            snap.value = bstr_to_string(&v);
        }
    }
    snap.is_editable_text_input = is_uia_text_input_control(snap.control_type, has_editable_val);
    snap.name = unsafe { focused.CurrentName() }
        .map(|b| bstr_to_string(&b))
        .unwrap_or_default();
    snap.help_text = unsafe { focused.CurrentHelpText() }
        .map(|b| bstr_to_string(&b))
        .unwrap_or_default();

    if !expand_candidates || snap.is_editable_text_input {
        return snap;
    }

    push_unique_label(&mut snap.candidate_labels, &snap.help_text);
    push_unique_label(&mut snap.candidate_labels, &snap.value);
    push_unique_label(&mut snap.candidate_labels, &snap.name);

    // 1. 焦点自身浅层 Text 子节点
    collect_element_candidate_labels(&uia, &focused, &mut snap.candidate_labels);

    // 2. 向上遍历最多 2 层父项寻找 ListItem / DataItem / TreeItem
    if let Ok(walker) = unsafe { uia.ControlViewWalker() } {
        let mut cur = focused.clone();
        for _ in 0..2 {
            let Ok(parent) = (unsafe { walker.GetParentElement(&cur) }) else {
                break;
            };
            let parent_ct = unsafe { parent.CurrentControlType() }.map(|c| c.0).unwrap_or(0);
            if parent_ct == UIA_ListItemControlTypeId.0
                || parent_ct == UIA_DataItemControlTypeId.0
                || parent_ct == UIA_TreeItemControlTypeId.0
            {
                collect_element_candidate_labels(&uia, &parent, &mut snap.candidate_labels);
                break;
            }
            cur = parent;
        }
    }

    // 3. 容器焦点时通过 SelectionPattern 读取首项
    if let Ok(sel_pat) =
        (unsafe { focused.GetCurrentPatternAs::<IUIAutomationSelectionPattern>(UIA_SelectionPatternId) })
        && let Ok(items) = (unsafe { sel_pat.GetCurrentSelection() })
        && unsafe { items.Length() }.unwrap_or(0) > 0
        && let Ok(first) = (unsafe { items.GetElement(0) })
    {
        collect_element_candidate_labels(&uia, &first, &mut snap.candidate_labels);
    }
    snap
}

fn extract_existing_path_from_raw(raw: &str, prober: &dyn SafePathProber) -> Option<String> {
    let s = clean_quoted_path_token(raw);
    let norm = normalize_abs_fs_path(&s);
    if norm.is_empty() {
        return None;
    }
    if path_exists_safe(&norm, prober) {
        Some(norm)
    } else {
        None
    }
}

fn get_known_folder_path(id: &GUID) -> Option<String> {
    let raw = unsafe { SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAG(0), None) }.ok()?;
    let s = unsafe { raw.to_string() }.ok();
    unsafe { CoTaskMemFree(Some(raw.0.cast())) };
    s.filter(|p| !p.is_empty())
}

/// 解析 `#32770` 对话框面包屑中的系统 KnownFolder 特殊名（如 "桌面" / "Desktop" / "下载"）。
fn resolve_dialog_known_folder_directory(
    special_name: &str,
    prober: &dyn SafePathProber,
) -> Option<String> {
    let target = strip_dialog_breadcrumb_prefix(special_name);
    if target.is_empty() {
        return None;
    }
    let specs: &[(&GUID, DialogKnownFolderKind)] = &[
        (&FOLDERID_Desktop, DialogKnownFolderKind::Desktop),
        (&FOLDERID_Documents, DialogKnownFolderKind::Documents),
        (&FOLDERID_Downloads, DialogKnownFolderKind::Downloads),
        (&FOLDERID_Pictures, DialogKnownFolderKind::Pictures),
        (&FOLDERID_Music, DialogKnownFolderKind::Music),
        (&FOLDERID_Videos, DialogKnownFolderKind::Videos),
        (&FOLDERID_Profile, DialogKnownFolderKind::Profile),
    ];
    let _sta = ScopedSta::new();
    for &(guid, _) in specs {
        let Some(path) = get_known_folder_path(guid) else {
            continue;
        };
        if !prober.probe(&path, false).is_accessible_directory() {
            continue;
        }
        if let Ok(pidl) = unsafe { SHGetKnownFolderIDList(guid, 0, None) }
            && !pidl.is_null()
        {
            let disp_res = unsafe { SHGetNameFromIDList(pidl, SIGDN_NORMALDISPLAY) };
            unsafe { CoTaskMemFree(Some(pidl.cast())) };
            if let Ok(disp_pwstr) = disp_res {
                let disp = unsafe { disp_pwstr.to_string() }.unwrap_or_default();
                unsafe { CoTaskMemFree(Some(disp_pwstr.0.cast())) };
                if !disp.is_empty() && disp.eq_ignore_ascii_case(&target) {
                    return Some(path);
                }
            }
        }
        if let Some(leaf) = std::path::Path::new(&path)
            .file_name()
            .and_then(|n| n.to_str())
            && leaf.eq_ignore_ascii_case(&target)
        {
            return Some(path);
        }
    }
    let alias = match_dialog_known_folder_alias(&target);
    if alias != DialogKnownFolderKind::None {
        for &(guid, kind) in specs {
            if kind == alias
                && let Some(path) = get_known_folder_path(guid)
                && prober.probe(&path, false).is_accessible_directory()
            {
                return Some(path);
            }
        }
    }
    None
}

fn read_listbox_focused_text_bounded(lb_hwnd: HWND) -> Option<String> {
    if lb_hwnd.0.is_null() || !unsafe { IsWindow(Some(lb_hwnd)).as_bool() } {
        return None;
    }
    let style = unsafe { GetWindowLongPtrW(lb_hwnd, GWL_STYLE) };
    let is_owner_draw = (style & (LBS_OWNERDRAWFIXED_BIT | LBS_OWNERDRAWVARIABLE_BIT)) != 0;
    if is_owner_draw && (style & LBS_HASSTRINGS_BIT) == 0 {
        return None;
    }
    let mut cur_sel: usize = 0;
    let ok1 = unsafe {
        SendMessageTimeoutW(
            lb_hwnd,
            LB_GETCURSEL_MSG,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            60,
            Some(&mut cur_sel),
        )
    };
    if ok1.0 == 0 || (cur_sel as isize) < 0 {
        return None;
    }
    let mut text_len: usize = 0;
    let ok2 = unsafe {
        SendMessageTimeoutW(
            lb_hwnd,
            LB_GETTEXTLEN_MSG,
            WPARAM(cur_sel),
            LPARAM(0),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            60,
            Some(&mut text_len),
        )
    };
    if ok2.0 == 0 || text_len == 0 || text_len > 4096 {
        return None;
    }
    let mut buf = vec![0u16; text_len + 2];
    let mut copied: usize = 0;
    let ok3 = unsafe {
        SendMessageTimeoutW(
            lb_hwnd,
            LB_GETTEXT_MSG,
            WPARAM(cur_sel),
            LPARAM(buf.as_mut_ptr() as isize),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            60,
            Some(&mut copied),
        )
    };
    if ok3.0 == 0 {
        return None;
    }
    let nul = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let s = String::from_utf16_lossy(&buf[..nul]);
    if s.is_empty() { None } else { Some(s) }
}

fn extract_shell_browser_selection(
    browser: &IShellBrowser,
    prober: &dyn SafePathProber,
) -> Option<String> {
    let view = unsafe { browser.QueryActiveShellView() }.ok()?;
    let sel_array = unsafe { view.GetItemObject::<IShellItemArray>(SVGIO_SELECTION) }.ok()?;
    let count = unsafe { sel_array.GetCount() }.unwrap_or(0);
    if count == 0 {
        return None;
    }
    let item = unsafe { sel_array.GetItemAt(0) }.ok()?;
    let pwstr = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }.ok()?;
    let path_str = unsafe { pwstr.to_string() }.unwrap_or_default();
    unsafe { CoTaskMemFree(Some(pwstr.0.cast())) };
    if !path_str.is_empty() && path_exists_safe(&path_str, prober) {
        Some(path_str)
    } else {
        None
    }
}

/// Explorer / 桌面选区解析（支持 Win11 多标签 `IShellBrowser::GetWindow() == activeTab` 精确匹配）。
fn resolve_explorer_or_desktop_selection(
    fg_root: HWND,
    root_class: &str,
    prober: &dyn SafePathProber,
) -> QuickLookResolveResult {
    let _sta = ScopedSta::new();
    let Ok(shell_windows) =
        (unsafe { CoCreateInstance::<_, IShellWindows>(&ShellWindows, None, CLSCTX_ALL) })
    else {
        return QuickLookResolveResult::default();
    };

    let is_desktop = root_class == "Progman" || root_class == "WorkerW";
    if is_desktop {
        let mut hwnd_desk = 0i32;
        let empty = VARIANT::default();
        if let Ok(disp) = unsafe {
            shell_windows.FindWindowSW(&empty, &empty, SWC_DESKTOP, &mut hwnd_desk, SWFO_NEEDDISPATCH)
        } && let Ok(sp) = disp.cast::<IServiceProvider>()
            && let Ok(browser) = (unsafe { sp.QueryService::<IShellBrowser>(&SID_STopLevelBrowser) })
            && let Some(path) = extract_shell_browser_selection(&browser, prober)
        {
            return QuickLookResolveResult {
                status: QuickLookResolveStatus::MatchedFile,
                file_path: path,
            };
        }
        return QuickLookResolveResult::default();
    }

    let active_tab = find_active_shell_tab_hwnd(fg_root);
    let count = unsafe { shell_windows.Count() }.unwrap_or(0);
    let mut fallback_same_window: Option<String> = None;

    for i in 0..count {
        let v = VARIANT::from(i);
        let Ok(disp) = (unsafe { shell_windows.Item(&v) }) else {
            continue;
        };
        let Ok(app) = disp.cast::<IWebBrowserApp>() else {
            continue;
        };
        let top_h = unsafe { app.HWND() }.map(|h| HWND(h.0 as *mut c_void)).unwrap_or_default();
        if top_h.0.is_null() {
            continue;
        }
        if top_h != fg_root
            && !unsafe { IsChild(top_h, fg_root).as_bool() }
            && !unsafe { IsChild(fg_root, top_h).as_bool() }
        {
            continue;
        }
        let Ok(sp) = app.cast::<IServiceProvider>() else {
            continue;
        };
        let Ok(browser) = (unsafe { sp.QueryService::<IShellBrowser>(&SID_STopLevelBrowser) }) else {
            continue;
        };
        let browser_hwnd = unsafe { browser.GetWindow() }.unwrap_or_default();
        let exact_tab_match = active_tab.is_none_or(|tab| browser_hwnd == tab);
        let same_top = browser_hwnd == fg_root || browser_hwnd.0.is_null();
        if !exact_tab_match && !same_top {
            continue;
        }
        if let Some(sel_path) = extract_shell_browser_selection(&browser, prober) {
            if exact_tab_match {
                return QuickLookResolveResult {
                    status: QuickLookResolveStatus::MatchedFile,
                    file_path: sel_path,
                };
            }
            if fallback_same_window.is_none() {
                fallback_same_window = Some(sel_path);
            }
        }
    }

    if let Some(path) = fallback_same_window {
        QuickLookResolveResult {
            status: QuickLookResolveStatus::MatchedFile,
            file_path: path,
        }
    } else {
        QuickLookResolveResult::default()
    }
}

fn find_visible_listview_child_bounded(parent: HWND) -> Option<HWND> {
    let lv_w = to_wide_nul("SysListView32");
    let mut prev = HWND::default();
    for _ in 0..8 {
        let Ok(lv) = (unsafe {
            FindWindowExW(
                Some(parent),
                if prev.0.is_null() { None } else { Some(prev) },
                PCWSTR(lv_w.as_ptr()),
                PCWSTR::null(),
            )
        }) else {
            break;
        };
        if lv.0.is_null() {
            break;
        }
        if unsafe { IsWindowVisible(lv).as_bool() } {
            return Some(lv);
        }
        prev = lv;
    }
    None
}

/// `#32770` 标准文件对话框选区解析（含 SysListView32 直读、KnownFolder 解析、`combo_1148` 读取与防旧文本污染裁决）。
fn resolve_file_dialog_selection(
    fg_root: HWND,
    focus_hwnd: Option<HWND>,
    focus_class: &str,
    prober: &dyn SafePathProber,
) -> QuickLookResolveResult {
    let uia = query_focused_uia_snapshot(true);
    if uia.is_editable_text_input {
        return QuickLookResolveResult {
            status: QuickLookResolveStatus::TextInputFocused,
            file_path: String::new(),
        };
    }

    // 1. 优先对 SysListView32 做跨进程直读
    let mut focused_item_name = String::new();
    if let Some(fh) = focus_hwnd {
        if focus_class.eq_ignore_ascii_case("SysListView32") {
            if let Some(txt) = read_listview_focused_text_cross_process(fh) {
                focused_item_name = txt;
            }
        } else if focus_class.eq_ignore_ascii_case("SHELLDLL_DefView")
            && let Some(lv) = find_visible_listview_child_bounded(fh)
            && let Some(txt) = read_listview_focused_text_cross_process(lv)
        {
            focused_item_name = txt;
        }
    }

    let uia_focused_container = uia.control_type == UIA_ListControlTypeId.0
        || uia.control_type == UIA_DataGridControlTypeId.0
        || uia.control_type == UIA_TreeControlTypeId.0;
    if focused_item_name.is_empty() && !uia_focused_container && !uia.name.is_empty() {
        focused_item_name = uia.name.clone();
    }

    #[derive(Default)]
    struct Refs {
        toolbars: Vec<HWND>,
        edit_41477: Option<HWND>,
        edit_1152: Option<HWND>,
        combo_1148: Option<HWND>,
        combo_1137: Option<HWND>,
    }
    unsafe extern "system" fn cb(child: HWND, lparam: LPARAM) -> BOOL {
        let r = unsafe { &mut *(lparam.0 as *mut Refs) };
        let cls = get_class_name(child);
        let id = unsafe { GetDlgCtrlID(child) };
        if cls == "ToolbarWindow32" && unsafe { IsWindowVisible(child).as_bool() } {
            if r.toolbars.len() < 8 {
                r.toolbars.push(child);
            }
        } else if id == CTRL_ID_ADDRESS_EDIT && cls == "Edit" {
            r.edit_41477 = Some(child);
        } else if id == CTRL_ID_FILE_NAME_EDIT && cls == "Edit" {
            r.edit_1152 = Some(child);
        } else if id == CTRL_ID_FILE_NAME_COMBO {
            r.combo_1148 = Some(child);
        } else if id == CTRL_ID_LOOK_IN_COMBO {
            r.combo_1137 = Some(child);
        }
        BOOL(1)
    }
    let mut refs = Refs {
        edit_1152: unsafe { GetDlgItem(Some(fg_root), CTRL_ID_FILE_NAME_EDIT).ok() },
        combo_1148: unsafe { GetDlgItem(Some(fg_root), CTRL_ID_FILE_NAME_COMBO).ok() },
        combo_1137: unsafe { GetDlgItem(Some(fg_root), CTRL_ID_LOOK_IN_COMBO).ok() },
        ..Default::default()
    };
    unsafe {
        let _ = EnumChildWindows(Some(fg_root), Some(cb), LPARAM(&mut refs as *mut _ as isize));
    }

    // 2. 读取底部文件名框候选（兼容 edit_1152 与 combo_1148）
    let mut edit_candidate = String::new();
    if let Some(e1152) = refs.edit_1152 {
        edit_candidate = clean_quoted_path_token(&read_window_text_bounded(e1152, 1024));
    }
    if edit_candidate.is_empty()
        && let Some(c1148) = refs.combo_1148
    {
        let edit_w = to_wide_nul("Edit");
        let target = unsafe { FindWindowExW(Some(c1148), None, PCWSTR(edit_w.as_ptr()), PCWSTR::null()) }
            .ok()
            .filter(|h| !h.0.is_null())
            .unwrap_or(c1148);
        edit_candidate = clean_quoted_path_token(&read_window_text_bounded(target, 1024));
    }

    // 3. 若编辑框本身是存在的绝对路径且与焦点项不冲突，直接采纳
    if !edit_candidate.is_empty()
        && let Some(abs) = extract_existing_path_from_raw(&edit_candidate, prober)
        && does_absolute_path_match_focused_item(&abs, &focused_item_name)
    {
        return QuickLookResolveResult {
            status: QuickLookResolveStatus::MatchedFile,
            file_path: abs,
        };
    }

    // 4. 解析 #32770 当前真实磁盘目录（面包屑 / 41477 / 1137 + KnownFolder 特殊名）
    let mut current_dir = String::new();
    for tb in &refs.toolbars {
        let txt = read_window_text_bounded(*tb, 1024);
        if let Some(d) = parse_dialog_breadcrumb_directory(&txt)
            && prober.probe(&d, false).is_accessible_directory()
        {
            current_dir = d;
            break;
        }
        if let Some(kf) = resolve_dialog_known_folder_directory(&txt, prober) {
            current_dir = kf;
            break;
        }
    }
    if current_dir.is_empty()
        && let Some(e41477) = refs.edit_41477
    {
        let txt = read_window_text_bounded(e41477, 1024);
        if let Some(d) = parse_dialog_breadcrumb_directory(&txt)
            && prober.probe(&d, false).is_accessible_directory()
        {
            current_dir = d;
        } else if let Some(kf) = resolve_dialog_known_folder_directory(&txt, prober) {
            current_dir = kf;
        }
    }
    if current_dir.is_empty()
        && let Some(c1137) = refs.combo_1137
    {
        let txt = read_window_text_bounded(c1137, 520);
        if let Some(d) = parse_dialog_breadcrumb_directory(&txt)
            && prober.probe(&d, false).is_accessible_directory()
        {
            current_dir = d;
        } else if let Some(kf) = resolve_dialog_known_folder_directory(&txt, prober) {
            current_dir = kf;
        }
    }

    if current_dir.is_empty() {
        for raw in &uia.candidate_labels {
            if let Some(p) = extract_existing_path_from_raw(raw, prober) {
                return QuickLookResolveResult {
                    status: QuickLookResolveStatus::MatchedFile,
                    file_path: p,
                };
            }
        }
        return QuickLookResolveResult::default();
    }

    let dirs = vec![current_dir];
    let try_resolve = |raw_focus: &str| -> Option<String> {
        let best = select_best_dialog_item_name(raw_focus, &edit_candidate);
        if !best.is_empty() {
            if let Some(hit) = resolve_item_in_candidate_dirs(&best, &dirs, prober) {
                return Some(hit);
            }
            if !raw_focus.is_empty()
                && !best.eq_ignore_ascii_case(raw_focus)
                && let Some(hit_focus) = resolve_item_in_candidate_dirs(raw_focus, &dirs, prober)
            {
                return Some(hit_focus);
            }
        }
        None
    };

    if let Some(hit) = try_resolve(&focused_item_name) {
        return QuickLookResolveResult {
            status: QuickLookResolveStatus::MatchedFile,
            file_path: hit,
        };
    }

    for raw_label in &uia.candidate_labels {
        if raw_label.is_empty()
            || (uia_focused_container && raw_label == &uia.name)
            || raw_label == &focused_item_name
        {
            continue;
        }
        if let Some(direct) = extract_existing_path_from_raw(raw_label, prober) {
            return QuickLookResolveResult {
                status: QuickLookResolveStatus::MatchedFile,
                file_path: direct,
            };
        }
        let clean_label = clean_quoted_path_token(raw_label);
        if !is_valid_single_dialog_item_name(&clean_label) {
            continue;
        }
        if let Some(hit) = try_resolve(&clean_label) {
            return QuickLookResolveResult {
                status: QuickLookResolveStatus::MatchedFile,
                file_path: hit,
            };
        }
    }

    QuickLookResolveResult::default()
}

fn resolve_dopus_selection(
    fg_root: HWND,
    prober: &dyn SafePathProber,
) -> QuickLookResolveResult {
    let uia_fast = query_focused_uia_snapshot(false);
    if uia_fast.is_editable_text_input {
        return QuickLookResolveResult {
            status: QuickLookResolveStatus::TextInputFocused,
            file_path: String::new(),
        };
    }

    let xml_sel = run_dopusrt_info_xml(fg_root, "listsel", prober);
    let sels = parse_dopus_listsel_xml(&xml_sel, fg_root.0 as usize);
    for p in sels {
        if path_exists_safe(&p, prober) {
            return QuickLookResolveResult {
                status: QuickLookResolveStatus::MatchedFile,
                file_path: p,
            };
        }
    }

    let xml_paths = run_dopusrt_info_xml(fg_root, "paths", prober);
    let snap = parse_dopus_paths_xml(&xml_paths, fg_root.0 as usize);
    if snap.target_lister_matched_virtual_only {
        return QuickLookResolveResult::default();
    }
    if !snap.active_folder.is_empty() {
        let uia = query_focused_uia_snapshot(true);
        if uia.is_editable_text_input {
            return QuickLookResolveResult {
                status: QuickLookResolveStatus::TextInputFocused,
                file_path: String::new(),
            };
        }
        let dirs = vec![snap.active_folder];
        for raw in &uia.candidate_labels {
            if let Some(p) = extract_existing_path_from_raw(raw, prober) {
                return QuickLookResolveResult {
                    status: QuickLookResolveStatus::MatchedFile,
                    file_path: p,
                };
            }
            if let Some(name) = parse_one_commander_item_name(raw)
                && let Some(hit) = resolve_item_in_candidate_dirs(&name, &dirs, prober)
            {
                return QuickLookResolveResult {
                    status: QuickLookResolveStatus::MatchedFile,
                    file_path: hit,
                };
            }
        }
    }
    QuickLookResolveResult::default()
}

/// Total Commander 双面板活动路径匹配（依据 `focus_hwnd` 几何重叠精准选出活动 `TPathPanel`）。
fn resolve_total_commander_selection(
    fg_root: HWND,
    focus_hwnd: Option<HWND>,
    prober: &dyn SafePathProber,
) -> QuickLookResolveResult {
    let mut focus_rect = RECT::default();
    let has_focus_rect = focus_hwnd
        .is_some_and(|fh| unsafe { GetWindowRect(fh, &mut focus_rect).is_ok() });

    struct PanelCand {
        dir: String,
        rect: RECT,
    }
    struct PanelCtx<'a> {
        panels: Vec<PanelCand>,
        prober: &'a dyn SafePathProber,
    }
    unsafe extern "system" fn cb(child: HWND, lparam: LPARAM) -> BOOL {
        let c = unsafe { &mut *(lparam.0 as *mut PanelCtx<'_>) };
        if !unsafe { IsWindowVisible(child).as_bool() } {
            return BOOL(1);
        }
        if get_class_name(child) == "TPathPanel" {
            let txt = read_window_text_bounded(child, 520);
            let dir = extract_directory_from_file_manager_text(FileManagerKind::TotalCommander, &txt);
            if !dir.is_empty() && c.prober.probe(&dir, false).is_accessible_directory() {
                let mut rc = RECT::default();
                let _ = unsafe { GetWindowRect(child, &mut rc) };
                c.panels.push(PanelCand { dir, rect: rc });
            }
        }
        BOOL(1)
    }
    let mut pctx = PanelCtx {
        panels: Vec::new(),
        prober,
    };
    unsafe {
        let _ = EnumChildWindows(Some(fg_root), Some(cb), LPARAM(&mut pctx as *mut _ as isize));
    }
    if pctx.panels.is_empty() {
        return QuickLookResolveResult::default();
    }

    if has_focus_rect && pctx.panels.len() > 1 {
        pctx.panels.sort_by(|a, b| {
            let overlap_x = |r: &RECT| {
                (r.right.min(focus_rect.right) - r.left.max(focus_rect.left)).max(0)
            };
            let dist_y = |r: &RECT| (focus_rect.top - r.bottom).abs();
            overlap_x(&b.rect)
                .cmp(&overlap_x(&a.rect))
                .then_with(|| dist_y(&a.rect).cmp(&dist_y(&b.rect)))
        });
    }
    let dirs: Vec<String> = pctx.panels.into_iter().map(|p| p.dir).collect();

    let uia = query_focused_uia_snapshot(true);
    if uia.is_editable_text_input {
        return QuickLookResolveResult {
            status: QuickLookResolveStatus::TextInputFocused,
            file_path: String::new(),
        };
    }
    for raw in &uia.candidate_labels {
        if let Some(p) = extract_existing_path_from_raw(raw, prober) {
            return QuickLookResolveResult {
                status: QuickLookResolveStatus::MatchedFile,
                file_path: p,
            };
        }
        if let Some(name) = parse_total_commander_item_name(raw)
            && let Some(hit) = resolve_item_in_candidate_dirs(&name, &dirs, prober)
        {
            return QuickLookResolveResult {
                status: QuickLookResolveStatus::MatchedFile,
                file_path: hit,
            };
        }
    }

    if let Some(fh) = focus_hwnd
        && let Some(raw_lb) = read_listbox_focused_text_bounded(fh)
        && let Some(name) = parse_total_commander_item_name(&raw_lb)
        && let Some(hit) = resolve_item_in_candidate_dirs(&name, &dirs, prober)
    {
        return QuickLookResolveResult {
            status: QuickLookResolveStatus::MatchedFile,
            file_path: hit,
        };
    }
    QuickLookResolveResult::default()
}

fn resolve_one_commander_selection(
    fg_root: HWND,
    prober: &dyn SafePathProber,
) -> QuickLookResolveResult {
    let uia = query_focused_uia_snapshot(true);
    if uia.is_editable_text_input {
        return QuickLookResolveResult {
            status: QuickLookResolveStatus::TextInputFocused,
            file_path: String::new(),
        };
    }
    for raw in &uia.candidate_labels {
        if let Some(p) = extract_existing_path_from_raw(raw, prober) {
            return QuickLookResolveResult {
                status: QuickLookResolveStatus::MatchedFile,
                file_path: p,
            };
        }
    }

    let _sta = ScopedSta::new();
    let Ok(uia_inst) =
        (unsafe { CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER) })
    else {
        return QuickLookResolveResult::default();
    };
    let Ok(root) = (unsafe { uia_inst.ElementFromHandle(fg_root) }) else {
        return QuickLookResolveResult::default();
    };
    let aid_var = VARIANT::from(BSTR::from("CurrentPathGet"));
    let Ok(cond) =
        (unsafe { uia_inst.CreatePropertyCondition(UIA_AutomationIdPropertyId, &aid_var) })
    else {
        return QuickLookResolveResult::default();
    };
    let Ok(el) = (unsafe { root.FindFirst(TreeScope_Descendants, &cond) }) else {
        return QuickLookResolveResult::default();
    };
    let dir_str = unsafe { el.CurrentName() }
        .map(|b| bstr_to_string(&b))
        .unwrap_or_default();
    let dir = extract_directory_from_file_manager_text(FileManagerKind::OneCommander, &dir_str);
    if dir.is_empty() {
        return QuickLookResolveResult::default();
    }
    let dirs = vec![dir];
    for raw in &uia.candidate_labels {
        if let Some(name) = parse_one_commander_item_name(raw)
            && let Some(hit) = resolve_item_in_candidate_dirs(&name, &dirs, prober)
        {
            return QuickLookResolveResult {
                status: QuickLookResolveStatus::MatchedFile,
                file_path: hit,
            };
        }
    }
    QuickLookResolveResult::default()
}

/// XYplorer 选区解析：官方 `WM_COPYDATA`（带引号 `"<curitem>"`）优先，失败回退 UIA + 标题/控件目录。
fn resolve_xyplorer_selection(
    fg_root: HWND,
    prober: &dyn SafePathProber,
) -> QuickLookResolveResult {
    let uia_fast = query_focused_uia_snapshot(false);
    if uia_fast.is_editable_text_input {
        return QuickLookResolveResult {
            status: QuickLookResolveStatus::TextInputFocused,
            file_path: String::new(),
        };
    }
    if let Some(bytes) =
        exchange_xyplorer_script_with_placeholder(fg_root, build_xyplorer_selected_items_script)
    {
        let reply_str = decode_xyplorer_reply_bytes(&bytes);
        for p in parse_xyplorer_selected_items_reply(&reply_str) {
            if path_exists_safe(&p, prober) {
                return QuickLookResolveResult {
                    status: QuickLookResolveStatus::MatchedFile,
                    file_path: p,
                };
            }
        }
    }

    // IPC 失败时回退：UIA 焦点标签 + 窗口标题目录（零剪贴板污染）
    let mut dirs = Vec::new();
    let title = read_window_text_bounded(fg_root, 520);
    let title_dir = extract_directory_from_file_manager_text(FileManagerKind::Xyplorer, &title);
    if !title_dir.is_empty() && prober.probe(&title_dir, false).is_accessible_directory() {
        dirs.push(title_dir);
    }
    let uia = query_focused_uia_snapshot(true);
    if uia.is_editable_text_input {
        return QuickLookResolveResult {
            status: QuickLookResolveStatus::TextInputFocused,
            file_path: String::new(),
        };
    }
    for raw in &uia.candidate_labels {
        if let Some(p) = extract_existing_path_from_raw(raw, prober) {
            return QuickLookResolveResult {
                status: QuickLookResolveStatus::MatchedFile,
                file_path: p,
            };
        }
        if let Some(name) = parse_one_commander_item_name(raw)
            && let Some(hit) = resolve_item_in_candidate_dirs(&name, &dirs, prober)
        {
            return QuickLookResolveResult {
                status: QuickLookResolveStatus::MatchedFile,
                file_path: hit,
            };
        }
    }
    QuickLookResolveResult::default()
}

fn resolve_arke_selection(fg_root: HWND, prober: &dyn SafePathProber) -> QuickLookResolveResult {
    let uia_fast = query_focused_uia_snapshot(false);
    if uia_fast.is_editable_text_input {
        return QuickLookResolveResult {
            status: QuickLookResolveStatus::TextInputFocused,
            file_path: String::new(),
        };
    }
    let snap = query_arke_window_state(fg_root, true);
    if snap.valid {
        for p in snap.active_selection_paths_utf8 {
            if path_exists_safe(&p, prober) {
                return QuickLookResolveResult {
                    status: QuickLookResolveStatus::MatchedFile,
                    file_path: p,
                };
            }
        }
    }
    QuickLookResolveResult::default()
}

/// 酷呆 / 360 桌面 / 通用现代管理器选区解析（含 360 L2 跨进程 `SysListView32` 与 L3 防串台安全回退）。
fn resolve_desktop_overlay_or_generic(
    fg_root: HWND,
    root_class: &str,
    focus_hwnd: Option<HWND>,
    is_desktop360_ctx: bool,
    is_standalone_360_box: bool,
    prober: &dyn SafePathProber,
) -> QuickLookResolveResult {
    let uia = query_focused_uia_snapshot(true);
    if uia.is_editable_text_input {
        return QuickLookResolveResult {
            status: QuickLookResolveStatus::TextInputFocused,
            file_path: String::new(),
        };
    }
    for raw in &uia.candidate_labels {
        if let Some(p) = extract_existing_path_from_raw(raw, prober) {
            return QuickLookResolveResult {
                status: QuickLookResolveStatus::MatchedFile,
                file_path: p,
            };
        }
    }

    let mut dirs = Vec::new();
    let title = read_window_text_bounded(fg_root, 520);
    let tdir = extract_directory_from_file_manager_text(FileManagerKind::WindowsExplorer, &title);
    if !tdir.is_empty() && prober.probe(&tdir, false).is_accessible_directory() {
        dirs.push(tdir);
    }
    if let Some(desk) = get_known_folder_path(&FOLDERID_Desktop) {
        dirs.push(desk);
    }
    if let Some(pub_desk) = get_known_folder_path(&FOLDERID_PublicDesktop) {
        dirs.push(pub_desk);
    }

    // L1: UIA 候选标签
    for raw in &uia.candidate_labels {
        if let Some(hit) = resolve_item_in_candidate_dirs(raw, &dirs, prober) {
            return QuickLookResolveResult {
                status: QuickLookResolveStatus::MatchedFile,
                file_path: hit,
            };
        }
    }

    // L2: 跨进程 SysListView32 直读（面向 360 桌面分区盒 / 酷呆托管列表）
    if let Some(fh) = focus_hwnd {
        let lv = if get_class_name(fh).eq_ignore_ascii_case("SysListView32") {
            Some(fh)
        } else {
            find_visible_listview_child_bounded(fh)
        };
        if let Some(lv_hwnd) = lv
            && let Some(item_text) = read_listview_focused_text_cross_process(lv_hwnd)
            && let Some(hit) = resolve_item_in_candidate_dirs(&item_text, &dirs, prober)
        {
            return QuickLookResolveResult {
                status: QuickLookResolveStatus::MatchedFile,
                file_path: hit,
            };
        }
    }

    // L3: 360 桌面未接管原生桌面时的安全回退（防跨盒串台）
    if is_desktop360_ctx
        && matches!(root_class, "Progman" | "WorkerW")
        && !is_standalone_360_box
        && let Some(fh) = focus_hwnd
        && get_class_name(fh).eq_ignore_ascii_case("SysListView32")
        && !is_hwnd_or_ancestor_desktop360_layer(fh, fg_root)
        && !is_desktop_taken_over_by_coodesker(fg_root)
    {
        let native = resolve_explorer_or_desktop_selection(fg_root, root_class, prober);
        if native.status == QuickLookResolveStatus::MatchedFile {
            return native;
        }
    }

    QuickLookResolveResult::default()
}

pub(super) fn can_handle_foreground_fast_win32(settings: &QuickLookAdapterSettings) -> bool {
    let fg = unsafe { GetForegroundWindow() };
    if fg.0.is_null()
        || !unsafe { IsWindow(Some(fg)).as_bool() }
        || unsafe { IsIconic(fg).as_bool() }
    {
        return false;
    }
    let mut fg_root = unsafe { GetAncestor(fg, GA_ROOT) };
    if fg_root.0.is_null() {
        fg_root = fg;
    }
    let root_cls = get_class_name(fg_root);
    let focus = collect_focus_info(fg_root, &root_cls, true);
    if focus.has_caret
        || focus.in_menu_mode
        || focus.blocked_by_input_or_foreign_focus
        || is_text_input_control_class(&focus.focus_class)
    {
        return false;
    }

    let proc_name = get_process_name_from_window(fg_root);
    let proc_lower = proc_name.to_ascii_lowercase();
    let focus_proc = focus
        .focus_hwnd
        .map(get_process_name_from_window)
        .unwrap_or_default();

    // 1. 酷呆 / 360 桌面优先于原生 Explorer 桌面判定，防止接管层跌入 SWC_DESKTOP
    if is_coodesker_window(&root_cls, &proc_name)
        || is_coodesker_window(&focus.focus_class, &focus_proc)
    {
        return settings.coodesker;
    }
    if is_desktop360_window(&root_cls, &proc_name)
        || is_desktop360_window(&focus.focus_class, &focus_proc)
    {
        return settings.desktop360;
    }

    // 2. `#32770` 标准文件对话框：严格走列表白名单 + 可见行内 Edit 护栏
    if root_cls == "#32770" {
        if !settings.file_dialog {
            return false;
        }
        let Some(fh) = focus.focus_hwnd else {
            return false;
        };
        let anc_owned = collect_ancestor_classes(fh, fg_root);
        let anc_refs: Vec<&str> = anc_owned.iter().map(String::as_str).collect();
        if !evaluate_file_dialog_fast_path(
            &root_cls,
            &focus.focus_class,
            &anc_refs,
            focus.has_caret,
            focus.in_menu_mode,
        ) {
            return false;
        }
        return !has_visible_shell_view_inline_edit(fg_root, true);
    }

    // 3. Windows Explorer / 原生桌面：列表白名单 + 酷呆接管防串台 + 行内重命名护栏
    if matches!(
        root_cls.as_str(),
        "CabinetWClass" | "ExploreWClass" | "Progman" | "WorkerW"
    ) {
        let is_desktop = matches!(root_cls.as_str(), "Progman" | "WorkerW");
        if is_desktop && is_desktop_taken_over_by_coodesker(fg_root) {
            return settings.coodesker;
        }
        if !is_explorer_list_focus_class(&focus.focus_class) {
            return false;
        }
        let scan_root = if is_desktop {
            fg_root
        } else {
            find_active_shell_tab_hwnd(fg_root).unwrap_or(fg_root)
        };
        return !has_visible_shell_view_inline_edit(scan_root, !is_desktop);
    }

    // 4. 第三方文件管理器按类白名单与行内 Edit 护栏放行
    let core_kind = FileManagerAdapterRegistry::identify_file_manager(&proc_name, &root_cls);
    match core_kind {
        CoreFileManagerKind::DirectoryOpus => {
            if !settings.directory_opus
                || !evaluate_dopus_fast_path(
                    &root_cls,
                    &proc_lower,
                    &focus.focus_class,
                    focus.has_caret,
                    focus.in_menu_mode,
                )
            {
                return false;
            }
            !focus
                .focus_hwnd
                .is_some_and(|fh| fh != fg_root && has_visible_direct_edit_child_fast(fh))
        }
        CoreFileManagerKind::TotalCommander => {
            if !settings.total_commander
                || !evaluate_totalcmd_fast_path(
                    &root_cls,
                    &proc_lower,
                    &focus.focus_class,
                    focus.has_caret,
                    focus.in_menu_mode,
                )
            {
                return false;
            }
            !focus
                .focus_hwnd
                .is_some_and(|fh| fh != fg_root && has_visible_direct_edit_child_fast(fh))
        }
        CoreFileManagerKind::Xyplorer => {
            if !settings.xyplorer
                || !evaluate_xyplorer_fast_path(
                    &root_cls,
                    &proc_lower,
                    &focus.focus_class,
                    focus.has_caret,
                    focus.in_menu_mode,
                )
            {
                return false;
            }
            !focus
                .focus_hwnd
                .is_some_and(|fh| fh != fg_root && has_visible_direct_edit_child_fast(fh))
        }
        CoreFileManagerKind::OneCommander => settings.one_commander,
        CoreFileManagerKind::Arke => settings.arke,
        CoreFileManagerKind::None => false,
        _ => true,
    }
}

pub(super) fn resolve_selected_file_for_window_win32(
    raw_hwnd: usize,
    settings: &QuickLookAdapterSettings,
    prober: &dyn SafePathProber,
) -> QuickLookResolveResult {
    let hwnd = HWND(raw_hwnd as *mut c_void);
    if hwnd.0.is_null()
        || !unsafe { IsWindow(Some(hwnd)).as_bool() }
        || unsafe { IsIconic(hwnd).as_bool() }
    {
        return QuickLookResolveResult::default();
    }
    let mut fg_root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    if fg_root.0.is_null() {
        fg_root = hwnd;
    }
    let root_cls = get_class_name(fg_root);
    let focus = collect_focus_info(fg_root, &root_cls, true);
    if focus.has_caret
        || focus.in_menu_mode
        || focus.blocked_by_input_or_foreign_focus
        || is_text_input_control_class(&focus.focus_class)
    {
        return QuickLookResolveResult {
            status: if focus.has_caret
                || focus.blocked_by_input_or_foreign_focus
                || is_text_input_control_class(&focus.focus_class)
            {
                QuickLookResolveStatus::TextInputFocused
            } else {
                QuickLookResolveStatus::None
            },
            file_path: String::new(),
        };
    }

    let proc_name = get_process_name_from_window(fg_root);
    let focus_proc = focus
        .focus_hwnd
        .map(get_process_name_from_window)
        .unwrap_or_default();

    if root_cls == "#32770" {
        if !settings.file_dialog {
            return QuickLookResolveResult::default();
        }
        if has_visible_shell_view_inline_edit(fg_root, true) {
            return QuickLookResolveResult {
                status: QuickLookResolveStatus::TextInputFocused,
                file_path: String::new(),
            };
        }
        return resolve_file_dialog_selection(fg_root, focus.focus_hwnd, &focus.focus_class, prober);
    }

    let is_coodesker_ctx = is_coodesker_window(&root_cls, &proc_name)
        || is_coodesker_window(&focus.focus_class, &focus_proc)
        || (matches!(root_cls.as_str(), "Progman" | "WorkerW")
            && is_desktop_taken_over_by_coodesker(fg_root));
    if is_coodesker_ctx {
        if !settings.coodesker {
            return QuickLookResolveResult::default();
        }
        return resolve_desktop_overlay_or_generic(
            fg_root,
            &root_cls,
            focus.focus_hwnd,
            false,
            false,
            prober,
        );
    }

    let is_standalone_360 = is_desktop360_window(&root_cls, &proc_name);
    let is_360_ctx = is_standalone_360
        || is_desktop360_window(&focus.focus_class, &focus_proc)
        || focus
            .focus_hwnd
            .is_some_and(|fh| is_hwnd_or_ancestor_desktop360_layer(fh, fg_root));
    if is_360_ctx {
        if !settings.desktop360 {
            return QuickLookResolveResult::default();
        }
        return resolve_desktop_overlay_or_generic(
            fg_root,
            &root_cls,
            focus.focus_hwnd,
            true,
            is_standalone_360,
            prober,
        );
    }

    if matches!(
        root_cls.as_str(),
        "CabinetWClass" | "ExploreWClass" | "Progman" | "WorkerW"
    ) {
        let is_desktop = matches!(root_cls.as_str(), "Progman" | "WorkerW");
        let scan_root = if is_desktop {
            fg_root
        } else {
            find_active_shell_tab_hwnd(fg_root).unwrap_or(fg_root)
        };
        if has_visible_shell_view_inline_edit(scan_root, !is_desktop) {
            return QuickLookResolveResult {
                status: QuickLookResolveStatus::TextInputFocused,
                file_path: String::new(),
            };
        }
        return resolve_explorer_or_desktop_selection(fg_root, &root_cls, prober);
    }

    let core_kind = FileManagerAdapterRegistry::identify_file_manager(&proc_name, &root_cls);
    match core_kind {
        CoreFileManagerKind::DirectoryOpus if settings.directory_opus => {
            resolve_dopus_selection(fg_root, prober)
        }
        CoreFileManagerKind::TotalCommander if settings.total_commander => {
            resolve_total_commander_selection(fg_root, focus.focus_hwnd, prober)
        }
        CoreFileManagerKind::OneCommander if settings.one_commander => {
            resolve_one_commander_selection(fg_root, prober)
        }
        CoreFileManagerKind::Arke if settings.arke => resolve_arke_selection(fg_root, prober),
        CoreFileManagerKind::Xyplorer if settings.xyplorer => {
            resolve_xyplorer_selection(fg_root, prober)
        }
        CoreFileManagerKind::None => QuickLookResolveResult::default(),
        _ => resolve_desktop_overlay_or_generic(
            fg_root,
            &root_cls,
            focus.focus_hwnd,
            false,
            false,
            prober,
        ),
    }
}
