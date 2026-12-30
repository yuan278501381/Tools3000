//! 有界 UIA 对话框探测与非标准对话框安全导航后端 (`win32_uia.rs`)。
//!
//! 职责边界：
//! - 隔离所有 `IUIAutomation` COM/UIA 遍历与写入逻辑（含 `ScopedComGuard` MTA 初始化）；
//! - 提供标准现代对话框的 UIA 辅助通道（面包屑空白计算、地址栏路径读取、Shell 选中子项、ValuePattern 兜底写入）；
//! - 提供非标准对话框（WPS / Qt5/6 / JetBrains）有界 BFS（硬预算 `<= 96` 节点，重型容器剪枝）、
//!   WPS 折叠面包屑优先激活、`ValuePattern::SetValue` + 定向回车及底部文件名无损恢复。

use std::path::Path;

use crate::navigator::NonStandardDialogInspection;
use crate::policy::NonStandardDialogKind;
use crate::tracker::SafePathProber;

#[cfg(windows)]
pub(crate) use win32_uia_impl::{
    find_breadcrumb_blank_client_x_via_uia, navigate_non_standard_uia, uia_get_address_bar_path,
    uia_get_selected_shell_child, uia_set_value_text,
};

/// 跨平台统一入口：探测非标准对话框（WPS / Qt5/6 / JetBrains）的有界 UIA 快照。
pub(crate) fn inspect_non_standard_window(
    dialog_hwnd: usize,
    kind: NonStandardDialogKind,
    is_wps_office: bool,
    prober: &dyn SafePathProber,
) -> Option<NonStandardDialogInspection> {
    if dialog_hwnd == 0 || kind == NonStandardDialogKind::None {
        return None;
    }
    #[cfg(windows)]
    {
        win32_uia_impl::inspect_non_standard_window_win32(dialog_hwnd, kind, is_wps_office, prober)
    }
    #[cfg(not(windows))]
    {
        let _ = (kind, is_wps_office, prober);
        None
    }
}

#[cfg(windows)]
mod win32_uia_impl {
    use super::*;
    use std::collections::VecDeque;
    use std::thread;
    use std::time::Duration;

    use t3k_logging::t3k_info;
    use windows::Win32::Foundation::{HWND, POINT, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::ScreenToClient;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
    };
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationValuePattern,
        TreeScope_Children, TreeScope_Descendants, TreeScope_Subtree, UIA_AutomationIdPropertyId,
        UIA_ButtonControlTypeId, UIA_CheckBoxControlTypeId, UIA_ComboBoxControlTypeId,
        UIA_ControlTypePropertyId, UIA_CustomControlTypeId, UIA_DataGridControlTypeId,
        UIA_DataItemControlTypeId, UIA_EditControlTypeId, UIA_GroupControlTypeId,
        UIA_ImageControlTypeId, UIA_ListControlTypeId, UIA_ListItemControlTypeId,
        UIA_PaneControlTypeId, UIA_RadioButtonControlTypeId,
        UIA_SelectionItemIsSelectedPropertyId, UIA_TabItemControlTypeId, UIA_TableControlTypeId,
        UIA_TextControlTypeId, UIA_ToolBarControlTypeId, UIA_TreeControlTypeId,
        UIA_ValuePatternId,
    };
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP};
    use windows::core::{BOOL, BSTR};

    use crate::constants::{
        DIALOG_CROSS_PROCESS_TIMEOUT_MS, DIALOG_NON_STD_VERIFY_STEP_MS,
        NON_STD_UIA_MAX_EDIT_CANDIDATES, NON_STD_UIA_MAX_VISITED_NODES, NON_STD_UIA_MAX_WALK_DEPTH,
    };
    use crate::navigator::{
        NavigationPlan, extract_local_dir_path_from_non_standard_text,
        is_heavy_pruned_uia_control_type_id, sanitize_shell_text,
    };
    use crate::policy::{
        DialogMode, NonStandardEditCandidate, NonStandardEditRole, NonStandardEditSelection,
        NonStandardUiaVerificationSignals, compute_breadcrumb_blank_click_x, fold_lower_str,
        is_likely_search_or_filter_edit, is_wps_office_process_name,
        looks_like_local_or_unc_path_text, normalize_dialog_ui_label,
        select_best_non_standard_edit_candidate, verify_non_standard_dialog_uia_signals,
    };
    use crate::win32_backend::win32_impl::{
        MK_LBUTTON_FLAG, extract_existing_directory, find_safe_address_edit_41477,
        get_current_dialog_folder_fast, get_process_name_from_window, get_window_text_timeout,
        hwnd_from_usize, is_directory_fast_safe, is_path_existing_fast_safe, is_win,
        make_lparam_xy, post_return_key_to_hwnd, win_rect,
    };

    #[inline]
    fn bstr_to_string(b: &BSTR) -> String {
        String::from_utf16_lossy(b)
    }

    #[inline]
    fn uia_bool(r: windows::core::Result<BOOL>, default: bool) -> bool {
        r.map(|b| b.as_bool()).unwrap_or(default)
    }

    #[inline]
    fn uia_name(el: &IUIAutomationElement) -> String {
        unsafe { el.CurrentName() }
            .map(|b| bstr_to_string(&b))
            .unwrap_or_default()
    }

    #[inline]
    fn uia_aid(el: &IUIAutomationElement) -> String {
        unsafe { el.CurrentAutomationId() }
            .map(|b| bstr_to_string(&b))
            .unwrap_or_default()
    }

    #[inline]
    fn uia_help(el: &IUIAutomationElement) -> String {
        unsafe { el.CurrentHelpText() }
            .map(|b| bstr_to_string(&b))
            .unwrap_or_default()
    }

    #[inline]
    fn uia_cls(el: &IUIAutomationElement) -> String {
        unsafe { el.CurrentClassName() }
            .map(|b| bstr_to_string(&b))
            .unwrap_or_default()
    }

    struct ScopedComGuard {
        initialized: bool,
    }

    impl ScopedComGuard {
        fn new_mta() -> Self {
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            // 若调用线程已为 STA，保留现有套间且不调用 CoUninitialize
            Self {
                initialized: hr.is_ok(),
            }
        }
    }

    impl Drop for ScopedComGuard {
        fn drop(&mut self) {
            if self.initialized {
                unsafe { CoUninitialize() };
            }
        }
    }

    fn create_uia_instance() -> Option<IUIAutomation> {
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok() }
    }

    pub(crate) fn uia_set_value_text(target_edit: HWND, text: &str) -> bool {
        let _com = ScopedComGuard::new_mta();
        let Some(uia) = create_uia_instance() else {
            return false;
        };
        let Ok(el) = (unsafe { uia.ElementFromHandle(target_edit) }) else {
            return false;
        };
        let Ok(vp) =
            (unsafe { el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) })
        else {
            return false;
        };
        unsafe { vp.SetValue(&BSTR::from(text)) }.is_ok()
    }

    pub(crate) fn find_breadcrumb_blank_client_x_via_uia(toolbar_hwnd: HWND) -> Option<i32> {
        let bar_screen = win_rect(toolbar_hwnd).filter(|r| (r.right - r.left) >= 24)?;
        let _com = ScopedComGuard::new_mta();
        let uia = create_uia_instance()?;
        let bar_elem = unsafe { uia.ElementFromHandle(toolbar_hwnd) }.ok()?;
        let true_cond = unsafe { uia.CreateTrueCondition() }.ok()?;
        let children = unsafe { bar_elem.FindAll(TreeScope_Children, &true_cond) }.ok()?;
        let count = unsafe { children.Length() }.ok()?.min(64);

        let mut max_item_right = bar_screen.left;
        let mut saw_visible = false;
        for i in 0..count {
            let Ok(item) = (unsafe { children.GetElement(i) }) else {
                continue;
            };
            if uia_bool(unsafe { item.CurrentIsOffscreen() }, true) {
                continue;
            }
            let Ok(rc) = (unsafe { item.CurrentBoundingRectangle() }) else {
                continue;
            };
            if rc.right <= rc.left || rc.bottom <= rc.top {
                continue;
            }
            if rc.right > max_item_right {
                max_item_right = rc.right;
            }
            saw_visible = true;
        }
        if !saw_visible {
            return None;
        }
        compute_breadcrumb_blank_click_x(bar_screen.left, bar_screen.right, max_item_right, 8)
    }

    pub(crate) fn uia_get_address_bar_path(
        dialog_hwnd: HWND,
        prober: &dyn SafePathProber,
    ) -> String {
        let mut dummy = None;
        let fast = get_current_dialog_folder_fast(dialog_hwnd, &mut dummy, prober);
        if !fast.is_empty() {
            return fast;
        }
        let _com = ScopedComGuard::new_mta();
        let Some(uia) = create_uia_instance() else {
            return String::new();
        };
        let Ok(dlg_elem) = (unsafe { uia.ElementFromHandle(dialog_hwnd) }) else {
            return String::new();
        };
        let aid_var = VARIANT::from(BSTR::from("41477"));
        if let Ok(addr_cond) =
            (unsafe { uia.CreatePropertyCondition(UIA_AutomationIdPropertyId, &aid_var) })
            && let Ok(roots) = (unsafe { dlg_elem.FindAll(TreeScope_Descendants, &addr_cond) })
            && let Ok(true_cond) = (unsafe { uia.CreateTrueCondition() })
        {
            let root_count = unsafe { roots.Length() }.unwrap_or(0);
            for r_idx in 0..root_count {
                let Ok(root_el) = (unsafe { roots.GetElement(r_idx) }) else {
                    continue;
                };
                let offscreen = uia_bool(unsafe { root_el.CurrentIsOffscreen() }, true);
                let Ok(rc) = (unsafe { root_el.CurrentBoundingRectangle() }) else {
                    continue;
                };
                if offscreen || rc.right <= rc.left || rc.bottom <= rc.top {
                    continue;
                }
                if let Ok(elems) = unsafe { root_el.FindAll(TreeScope_Subtree, &true_cond) } {
                    let count = unsafe { elems.Length() }.unwrap_or(0).min(64);
                    for i in 0..count {
                        let Ok(el) = (unsafe { elems.GetElement(i) }) else {
                            continue;
                        };
                        let p = extract_existing_directory(&uia_name(&el), prober);
                        if !p.is_empty() {
                            return p;
                        }
                    }
                }
            }
        }
        if let Some(dlg_rc) = win_rect(dialog_hwnd)
            && let Some(vis_edit) = find_safe_address_edit_41477(dialog_hwnd, dlg_rc, true)
        {
            let txt = get_window_text_timeout(vis_edit, 520, DIALOG_CROSS_PROCESS_TIMEOUT_MS);
            let p = extract_existing_directory(&txt, prober);
            if !p.is_empty() {
                return p;
            }
        }
        String::new()
    }

    pub(crate) fn uia_get_selected_shell_child(
        dialog_hwnd: HWND,
        current_folder: &str,
        prober: &dyn SafePathProber,
    ) -> String {
        if current_folder.is_empty() {
            return String::new();
        }
        let _com = ScopedComGuard::new_mta();
        let Some(uia) = create_uia_instance() else {
            return String::new();
        };
        let Ok(dlg_elem) = (unsafe { uia.ElementFromHandle(dialog_hwnd) }) else {
            return String::new();
        };
        let sel_var = VARIANT::from(true);
        let Ok(sel_cond) = (unsafe {
            uia.CreatePropertyCondition(UIA_SelectionItemIsSelectedPropertyId, &sel_var)
        }) else {
            return String::new();
        };
        let li_var = VARIANT::from(UIA_ListItemControlTypeId.0);
        let di_var = VARIANT::from(UIA_DataItemControlTypeId.0);
        let (Ok(li_cond), Ok(di_cond)) = (
            unsafe { uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &li_var) },
            unsafe { uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &di_var) },
        ) else {
            return String::new();
        };
        let Ok(item_cond) = (unsafe { uia.CreateOrCondition(&li_cond, &di_cond) }) else {
            return String::new();
        };
        let Ok(full_cond) = (unsafe { uia.CreateAndCondition(&sel_cond, &item_cond) }) else {
            return String::new();
        };
        let Ok(selected) = (unsafe { dlg_elem.FindFirst(TreeScope_Descendants, &full_cond) })
        else {
            return String::new();
        };
        let name = sanitize_shell_text(&uia_name(&selected));
        if name.is_empty() || name == "." || name == ".." || name.contains(['\\', '/']) {
            return String::new();
        }
        let cand = Path::new(current_folder)
            .join(&name)
            .to_string_lossy()
            .into_owned();
        if is_path_existing_fast_safe(&cand, prober) {
            cand
        } else {
            String::new()
        }
    }

    // ── 非标准对话框有界 UIA (<= 96 节点) ───────────────────────────────────

    struct UiaEditItem {
        candidate: NonStandardEditCandidate,
        element: IUIAutomationElement,
        value_pattern: IUIAutomationValuePattern,
    }

    struct UiaScanResult {
        has_button: bool,
        has_file_list_or_tree: bool,
        has_combo_box: bool,
        has_breadcrumb_address_container: bool,
        has_local_path_indicator: bool,
        has_cloud_keyword: bool,
        has_local_entry_keyword: bool,
        visited_nodes: u32,
        detected_mode: DialogMode,
        breadcrumb_rect: RECT,
        breadcrumb_element: Option<IUIAutomationElement>,
        extracted_local_folder: String,
        edits: Vec<UiaEditItem>,
        best_edit: NonStandardEditSelection,
    }

    fn scan_non_standard_dialog_bounded(
        uia: &IUIAutomation,
        root: &IUIAutomationElement,
        dialog_hwnd: HWND,
        kind: NonStandardDialogKind,
        prober: &dyn SafePathProber,
    ) -> UiaScanResult {
        let mut res = UiaScanResult {
            has_button: false,
            has_file_list_or_tree: false,
            has_combo_box: false,
            has_breadcrumb_address_container: false,
            has_local_path_indicator: false,
            has_cloud_keyword: false,
            has_local_entry_keyword: false,
            visited_nodes: 0,
            detected_mode: DialogMode::Unknown,
            breadcrumb_rect: RECT::default(),
            breadcrumb_element: None,
            extracted_local_folder: String::new(),
            edits: Vec::new(),
            best_edit: NonStandardEditSelection::default(),
        };
        let Ok(walker) = (unsafe { uia.ControlViewWalker() }) else {
            return res;
        };
        let dlg_rect = win_rect(dialog_hwnd).filter(|r| r.right > r.left && r.bottom > r.top);
        let (dlg_w, dlg_h) = dlg_rect.map_or((0.0, 0.0), |r| {
            ((r.right - r.left) as f32, (r.bottom - r.top) as f32)
        });

        let mut queue: VecDeque<(IUIAutomationElement, u32)> = VecDeque::new();
        queue.push_back((root.clone(), 0));

        while let Some((cur_elem, depth)) = queue.pop_front() {
            if res.visited_nodes >= NON_STD_UIA_MAX_VISITED_NODES {
                break;
            }
            if depth >= NON_STD_UIA_MAX_WALK_DEPTH {
                continue;
            }
            let Ok(mut child) = (unsafe { walker.GetFirstChildElement(&cur_elem) }) else {
                continue;
            };
            while res.visited_nodes < NON_STD_UIA_MAX_VISITED_NODES {
                res.visited_nodes += 1;
                let ct = unsafe { child.CurrentControlType() }.map(|c| c.0).unwrap_or(0);
                if matches!(
                    ct,
                    x if x == UIA_ListControlTypeId.0
                        || x == UIA_TreeControlTypeId.0
                        || x == UIA_DataGridControlTypeId.0
                        || x == UIA_TableControlTypeId.0
                ) {
                    res.has_file_list_or_tree = true;
                    match unsafe { walker.GetNextSiblingElement(&child) } {
                        Ok(next) => {
                            child = next;
                            continue;
                        }
                        Err(_) => break,
                    }
                }
                if is_heavy_pruned_uia_control_type_id(ct) {
                    match unsafe { walker.GetNextSiblingElement(&child) } {
                        Ok(next) => {
                            child = next;
                            continue;
                        }
                        Err(_) => break,
                    }
                }

                let is_enabled = uia_bool(unsafe { child.CurrentIsEnabled() }, false);
                let is_offscreen = uia_bool(unsafe { child.CurrentIsOffscreen() }, true);
                if is_enabled && !is_offscreen {
                    if ct == UIA_ButtonControlTypeId.0 {
                        res.has_button = true;
                        if res.detected_mode == DialogMode::Unknown {
                            let btn_norm = normalize_dialog_ui_label(&uia_name(&child));
                            if matches!(
                                btn_norm.as_str(),
                                "保存" | "儲存" | "save" | "导出" | "export"
                            ) {
                                res.detected_mode = DialogMode::SaveFile;
                            } else if matches!(
                                btn_norm.as_str(),
                                "打开" | "開啟" | "open" | "插入" | "insert"
                            ) {
                                res.detected_mode = DialogMode::OpenFile;
                            } else if matches!(btn_norm.as_str(), "选择文件夹" | "select folder")
                            {
                                res.detected_mode = DialogMode::PickFolder;
                            }
                        }
                    } else if ct == UIA_ComboBoxControlTypeId.0 {
                        res.has_combo_box = true;
                    } else if ct == UIA_EditControlTypeId.0
                        && res.edits.len() < NON_STD_UIA_MAX_EDIT_CANDIDATES
                        && let Ok(vp) = (unsafe {
                            child.GetCurrentPatternAs::<IUIAutomationValuePattern>(
                                UIA_ValuePatternId,
                            )
                        })
                        && !uia_bool(unsafe { vp.CurrentIsReadOnly() }, true)
                    {
                        let cur_val = unsafe { vp.CurrentValue() }
                            .map(|b| bstr_to_string(&b))
                            .unwrap_or_default();
                        let mut name = uia_name(&child);
                        let mut aid = uia_aid(&child);
                        let help = uia_help(&child);
                        let cls = uia_cls(&child);
                        if name.is_empty()
                            && let Ok(label_el) = (unsafe { child.CurrentLabeledBy() })
                        {
                            name = uia_name(&label_el);
                        }
                        if unsafe { cur_elem.CurrentControlType() }
                            .map(|c| c.0)
                            .unwrap_or(0)
                            == UIA_ComboBoxControlTypeId.0
                        {
                            if name.is_empty() {
                                name = uia_name(&cur_elem);
                            }
                            if aid.is_empty() {
                                aid = uia_aid(&cur_elem);
                            }
                        }
                        let has_focus = uia_bool(unsafe { child.CurrentHasKeyboardFocus() }, false);
                        let (mut rel_cx, mut rel_cy, mut rel_w) = (-1.0, -1.0, -1.0);
                        if let Some(dr) = dlg_rect
                            && let Ok(rc) = (unsafe { child.CurrentBoundingRectangle() })
                            && rc.right > rc.left
                            && rc.bottom > rc.top
                        {
                            rel_cx = ((rc.left + rc.right) as f32 * 0.5 - dr.left as f32) / dlg_w;
                            rel_cy = ((rc.top + rc.bottom) as f32 * 0.5 - dr.top as f32) / dlg_h;
                            rel_w = (rc.right - rc.left) as f32 / dlg_w;
                        }
                        if looks_like_local_or_unc_path_text(&cur_val) {
                            res.has_local_path_indicator = true;
                            if res.extracted_local_folder.is_empty()
                                && let Some(dir) =
                                    extract_local_dir_path_from_non_standard_text(&cur_val)
                                && is_directory_fast_safe(&dir, prober)
                            {
                                res.extracted_local_folder = dir;
                            }
                        }
                        res.edits.push(UiaEditItem {
                            candidate: NonStandardEditCandidate {
                                index: res.edits.len() as i32,
                                name,
                                automation_id: aid,
                                help_text: help,
                                class_name: cls,
                                current_value: cur_val,
                                rel_center_x: rel_cx,
                                rel_center_y: rel_cy,
                                rel_width: rel_w,
                                has_keyboard_focus: has_focus,
                            },
                            element: child.clone(),
                            value_pattern: vp,
                        });
                    }

                    // 面包屑地址栏容器 & 云端/本地线索识别
                    if matches!(
                        ct,
                        x if x == UIA_ToolBarControlTypeId.0
                            || x == UIA_PaneControlTypeId.0
                            || x == UIA_GroupControlTypeId.0
                            || x == UIA_CustomControlTypeId.0
                            || x == UIA_TextControlTypeId.0
                            || x == UIA_TabItemControlTypeId.0
                    ) && let Some(dr) = dlg_rect
                        && let Ok(rc) = (unsafe { child.CurrentBoundingRectangle() })
                        && rc.right > rc.left
                        && rc.bottom > rc.top
                    {
                        let rel_y = ((rc.top + rc.bottom) as f32 * 0.5 - dr.top as f32) / dlg_h;
                        let rel_x = ((rc.left + rc.right) as f32 * 0.5 - dr.left as f32) / dlg_w;
                        let rel_w = (rc.right - rc.left) as f32 / dlg_w;
                        if (0.0..0.42).contains(&rel_y) {
                            let raw_name = uia_name(&child);
                            let meta = format!(
                                "{} {}",
                                fold_lower_str(&raw_name),
                                fold_lower_str(&uia_aid(&child))
                            );
                            if [
                                "我的云文档",
                                "wps云文档",
                                "wps cloud",
                                "团队文档",
                                "企业云盘",
                            ]
                            .iter()
                            .any(|kw| meta.contains(kw))
                            {
                                res.has_cloud_keyword = true;
                            }
                            if [
                                "此电脑",
                                "我的电脑",
                                "本地",
                                "this pc",
                                "computer",
                                "local",
                                "桌面",
                                "desktop",
                            ]
                            .iter()
                            .any(|kw| meta.contains(kw))
                            {
                                res.has_local_entry_keyword = true;
                            }
                            let dir_from_name =
                                extract_local_dir_path_from_non_standard_text(&raw_name);
                            if let Some(ref dir) = dir_from_name {
                                res.has_local_path_indicator = true;
                                if res.extracted_local_folder.is_empty()
                                    && is_directory_fast_safe(dir, prober)
                                {
                                    res.extracted_local_folder = dir.clone();
                                }
                            }
                            if !res.has_breadcrumb_address_container
                                && ct != UIA_TextControlTypeId.0
                                && ct != UIA_TabItemControlTypeId.0
                                && rel_y < 0.36
                                && rel_x <= 0.72
                                && rel_w >= 0.18
                            {
                                let is_search = meta.contains("search")
                                    || meta.contains("搜索")
                                    || meta.contains("查找");
                                let is_addr = dir_from_name.is_some()
                                    || [
                                        "address",
                                        "breadcrumb",
                                        "path",
                                        "location",
                                        "地址",
                                        "路径",
                                    ]
                                    .iter()
                                    .any(|kw| meta.contains(kw));
                                if !is_search && is_addr {
                                    res.has_breadcrumb_address_container = true;
                                    res.breadcrumb_rect = rc;
                                    res.breadcrumb_element = Some(child.clone());
                                }
                            }
                        }
                    }

                    if !matches!(
                        ct,
                        x if x == UIA_ButtonControlTypeId.0
                            || x == UIA_EditControlTypeId.0
                            || x == UIA_TextControlTypeId.0
                            || x == UIA_ImageControlTypeId.0
                            || x == UIA_CheckBoxControlTypeId.0
                            || x == UIA_RadioButtonControlTypeId.0
                    ) && depth + 1 < NON_STD_UIA_MAX_WALK_DEPTH
                    {
                        queue.push_back((child.clone(), depth + 1));
                    }
                }
                match unsafe { walker.GetNextSiblingElement(&child) } {
                    Ok(next) => child = next,
                    Err(_) => break,
                }
            }
        }
        let cands: Vec<NonStandardEditCandidate> =
            res.edits.iter().map(|e| e.candidate.clone()).collect();
        res.best_edit = select_best_non_standard_edit_candidate(kind, &cands);
        if res.best_edit.role == NonStandardEditRole::AddressBar
            && res.best_edit.index >= 0
            && let Some(item) = res.edits.get(res.best_edit.index as usize)
            && let Some(dir) =
                extract_local_dir_path_from_non_standard_text(&item.candidate.current_value)
            && is_directory_fast_safe(&dir, prober)
        {
            res.extracted_local_folder = dir;
            res.has_local_path_indicator = true;
        }
        res
    }

    pub(crate) fn inspect_non_standard_window_win32(
        dialog_hwnd: usize,
        kind: NonStandardDialogKind,
        is_wps_office: bool,
        prober: &dyn SafePathProber,
    ) -> Option<NonStandardDialogInspection> {
        let dlg = hwnd_from_usize(dialog_hwnd);
        if !is_win(dlg) {
            return None;
        }
        let _com = ScopedComGuard::new_mta();
        let uia = create_uia_instance()?;
        let root = unsafe { uia.ElementFromHandle(dlg) }.ok()?;
        let scan = scan_non_standard_dialog_bounded(&uia, &root, dlg, kind, prober);

        let looks_cloud_only = scan.has_cloud_keyword
            && !scan.has_local_entry_keyword
            && !scan.has_local_path_indicator
            && !scan.has_breadcrumb_address_container
            && !scan.has_combo_box;

        let sig = NonStandardUiaVerificationSignals {
            kind,
            is_wps_office,
            has_button: scan.has_button,
            has_file_list_or_tree: scan.has_file_list_or_tree,
            has_breadcrumb_address_container: scan.has_breadcrumb_address_container,
            has_local_path_indicator: scan.has_local_path_indicator,
            has_cloud_only_indicator: looks_cloud_only,
            best_edit: scan.best_edit,
        };
        let verified = verify_non_standard_dialog_uia_signals(&sig);

        Some(NonStandardDialogInspection {
            kind,
            verified,
            is_wps_office,
            has_file_list_or_tree: scan.has_file_list_or_tree,
            has_button: scan.has_button,
            has_address_bar_edit: scan.best_edit.role == NonStandardEditRole::AddressBar,
            has_file_name_edit: scan.best_edit.role == NonStandardEditRole::FileNameEdit,
            has_breadcrumb_address_container: scan.has_breadcrumb_address_container,
            has_local_path_indicator: scan.has_local_path_indicator,
            looks_cloud_only,
            visited_nodes: scan.visited_nodes,
            best_edit: scan.best_edit,
            detected_mode: scan.detected_mode,
            current_folder: scan.extracted_local_folder,
        })
    }

    fn resolve_non_standard_key_target(dialog_hwnd: HWND, edit_elem: &IUIAutomationElement) -> HWND {
        if let Ok(native) = unsafe { edit_elem.CurrentNativeWindowHandle() } {
            let h = HWND(native.0);
            if is_win(h) {
                return h;
            }
        }
        dialog_hwnd
    }

    fn try_activate_wps_breadcrumb_to_address_bar(
        uia: &IUIAutomation,
        root: &IUIAutomationElement,
        dialog_hwnd: HWND,
        kind: NonStandardDialogKind,
        scan: &mut UiaScanResult,
        prober: &dyn SafePathProber,
    ) -> bool {
        if !scan.has_breadcrumb_address_container || !is_win(dialog_hwnd) {
            return false;
        }
        let mut click_target = dialog_hwnd;
        if let Some(ref bc_el) = scan.breadcrumb_element
            && let Ok(native) = unsafe { bc_el.CurrentNativeWindowHandle() }
        {
            let h = HWND(native.0);
            if is_win(h) {
                click_target = h;
            }
        }
        let width = scan.breadcrumb_rect.right - scan.breadcrumb_rect.left;
        let click_y = (scan.breadcrumb_rect.top + scan.breadcrumb_rect.bottom) / 2;
        let candidates = [
            (scan.breadcrumb_rect.right - 10).max(scan.breadcrumb_rect.left + 2),
            if width > 120 {
                scan.breadcrumb_rect.right - 28
            } else {
                scan.breadcrumb_rect.left + width / 2
            },
        ];
        for screen_x in candidates {
            let mut pt = POINT {
                x: screen_x,
                y: click_y,
            };
            if unsafe { !ScreenToClient(click_target, &mut pt).as_bool() } {
                continue;
            }
            let lp = make_lparam_xy(pt.x, pt.y);
            let _ = unsafe {
                PostMessageW(
                    Some(click_target),
                    WM_LBUTTONDOWN,
                    WPARAM(MK_LBUTTON_FLAG),
                    lp,
                )
            };
            let _ = unsafe { PostMessageW(Some(click_target), WM_LBUTTONUP, WPARAM(0), lp) };
            thread::sleep(Duration::from_millis(65));
            if !is_win(dialog_hwnd) {
                return false;
            }
            let refreshed = scan_non_standard_dialog_bounded(uia, root, dialog_hwnd, kind, prober);
            if refreshed.best_edit.role == NonStandardEditRole::AddressBar
                && refreshed.best_edit.index >= 0
                && (refreshed.best_edit.index as usize) < refreshed.edits.len()
            {
                *scan = refreshed;
                return true;
            }
        }
        false
    }

    pub(crate) fn navigate_non_standard_uia(
        dialog_hwnd: HWND,
        kind: NonStandardDialogKind,
        plan: &NavigationPlan,
        prober: &dyn SafePathProber,
    ) -> Result<(), String> {
        let _com = ScopedComGuard::new_mta();
        let uia =
            create_uia_instance().ok_or_else(|| "failed to create CUIAutomation".to_string())?;
        let root = unsafe { uia.ElementFromHandle(dialog_hwnd) }
            .map_err(|_| "UIA ElementFromHandle failed".to_string())?;

        let mut scan = scan_non_standard_dialog_bounded(&uia, &root, dialog_hwnd, kind, prober);
        if !scan.has_button || !scan.has_file_list_or_tree {
            return Err("non-standard dialog missing button or file list".to_string());
        }

        let proc_name = get_process_name_from_window(dialog_hwnd);
        let is_wps = is_wps_office_process_name(&proc_name);
        if (plan.activate_wps_breadcrumb_first
            || (kind == NonStandardDialogKind::QtFileDialog
                && is_wps
                && scan.best_edit.role != NonStandardEditRole::AddressBar))
            && scan.has_breadcrumb_address_container
        {
            let _ = try_activate_wps_breadcrumb_to_address_bar(
                &uia,
                &root,
                dialog_hwnd,
                kind,
                &mut scan,
                prober,
            );
        }

        if scan.best_edit.index < 0 || (scan.best_edit.index as usize) >= scan.edits.len() {
            return Err(format!(
                "no qualified address/filename edit (candidates={}, visited={})",
                scan.edits.len(),
                scan.visited_nodes
            ));
        }

        let chosen_idx = scan.best_edit.index as usize;
        let saved_original = scan.edits[chosen_idx].candidate.current_value.clone();
        let is_file_name_role = scan.best_edit.role == NonStandardEditRole::FileNameEdit;
        let target_edit = scan.edits[chosen_idx].element.clone();
        let target_vp = scan.edits[chosen_idx].value_pattern.clone();

        let mut nav_val = plan.target_folder.clone();
        if kind == NonStandardDialogKind::QtFileDialog
            && is_file_name_role
            && !nav_val.is_empty()
            && !nav_val.ends_with('\\')
        {
            nav_val.push('\\');
        }

        let _ = unsafe { target_edit.SetFocus() };
        unsafe { target_vp.SetValue(&BSTR::from(nav_val.as_str())) }
            .map_err(|_| "UIA ValuePattern::SetValue failed".to_string())?;

        let key_target = resolve_non_standard_key_target(dialog_hwnd, &target_edit);
        post_return_key_to_hwnd(key_target, false);

        if kind == NonStandardDialogKind::QtFileDialog && is_file_name_role {
            let mut consumed = false;
            for step in 0..10 {
                thread::sleep(Duration::from_millis(DIALOG_NON_STD_VERIFY_STEP_MS));
                if !is_win(dialog_hwnd) {
                    return Err("non-standard dialog closed unexpectedly".to_string());
                }
                let cur_val = unsafe { target_vp.CurrentValue() }
                    .map(|b| bstr_to_string(&b))
                    .unwrap_or_default();
                if !cur_val.eq_ignore_ascii_case(&nav_val) {
                    consumed = true;
                    break;
                }
                if step == 4 {
                    post_return_key_to_hwnd(key_target, true);
                }
            }
            if consumed {
                thread::sleep(Duration::from_millis(30));
            }
            let should_restore = plan.fill_file_name.is_none()
                && plan.restore_original_filename
                && !saved_original.is_empty()
                && !saved_original.contains(['\\', '/']);
            if should_restore && is_win(dialog_hwnd) {
                let _ = unsafe { target_vp.SetValue(&BSTR::from(saved_original.as_str())) };
            }
        }

        if let Some(ref fill_name) = plan.fill_file_name
            && !fill_name.is_empty()
            && is_win(dialog_hwnd)
        {
            if !is_file_name_role {
                thread::sleep(Duration::from_millis(80));
            }
            if is_win(dialog_hwnd) {
                let post_scan =
                    scan_non_standard_dialog_bounded(&uia, &root, dialog_hwnd, kind, prober);
                let mut best_idx: Option<usize> = None;
                let mut best_score = -10_000i32;
                for (i, item) in post_scan.edits.iter().enumerate() {
                    if is_likely_search_or_filter_edit(&item.candidate) {
                        continue;
                    }
                    let meta = format!(
                        "{} {} {}",
                        fold_lower_str(&item.candidate.name),
                        fold_lower_str(&item.candidate.automation_id),
                        fold_lower_str(&item.candidate.help_text)
                    );
                    let is_fn = meta.contains("filename")
                        || meta.contains("file name")
                        || meta.contains("文件名");
                    let mut sc = 0;
                    if is_fn {
                        sc += 100;
                    }
                    if item.candidate.rel_center_y >= 0.55 {
                        sc += 70;
                    }
                    if sc > best_score {
                        best_score = sc;
                        best_idx = Some(i);
                    }
                }
                if let Some(idx) = best_idx
                    && best_score >= 60
                {
                    let fn_item = &post_scan.edits[idx];
                    let _ = unsafe { fn_item.element.SetFocus() };
                    if unsafe { fn_item.value_pattern.SetValue(&BSTR::from(fill_name.as_str())) }
                        .is_ok()
                        && plan.confirm_open
                    {
                        thread::sleep(Duration::from_millis(30));
                        let fn_target =
                            resolve_non_standard_key_target(dialog_hwnd, &fn_item.element);
                        post_return_key_to_hwnd(fn_target, false);
                    }
                }
            }
        }

        t3k_info!(
            "非标对话框 UIA 安全导航完成: kind={:?}, role={:?}, visited={}",
            kind,
            scan.best_edit.role,
            scan.visited_nodes
        );
        Ok(())
    }
}
