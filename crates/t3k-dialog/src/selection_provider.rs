//! 空格快速预览 (QuickLook) 多文件管理器 / 桌面 / 对话框选中项策略分发引擎 (`selection_provider.rs`)。
//!
//! 严格对照原 C++ `src/core/utils/QuickLookSelectionProvider.cpp` & `XyplorerIntegrationClient.cpp`：
//! - 多态策略分发覆盖：Windows Explorer / 桌面、`#32770` 文件对话框、Directory Opus (`dopusrt /info listsel`)、
//!   Total Commander、OneCommander、Arke、XYplorer (`WM_COPYDATA`)、Coodesker / 360 桌面助手；
//! - 100% 路径存在性探测经 `SafePathProber`（0 裸 `GetFileAttributesW` / `SHGetFileInfoW`）；
//! - 严格遵守文本输入框 / IME / 菜单态护栏，防止 F2 内联重命名或地址栏编辑时误吞空格。

use std::path::Path;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use t3k_system::safe_path::{PathMediaClass, classify_path_media, has_valid_unc_share_syntax};

use crate::file_manager::{CoreFileManagerKind, FileManagerAdapterRegistry};
use crate::policy::{FileManagerKind, extract_directory_from_file_manager_text, fold_lower_str};
use crate::tracker::{SafePathProber, SystemSafePathProber};

/// QuickLook 选中路径解析状态。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuickLookResolveStatus {
    #[default]
    None = 0,
    MatchedFile = 1,
    /// 当前焦点位于可编辑文本框（如 F2 内联重命名、地址栏、搜索框），空格必须透传输入。
    TextInputFocused = 2,
}

/// QuickLook 选中项解析结果。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickLookResolveResult {
    pub status: QuickLookResolveStatus,
    pub file_path: String,
}

/// 各文件管理器适配器开关配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickLookAdapterSettings {
    pub total_commander: bool,
    pub coodesker: bool,
    pub one_commander: bool,
    pub arke: bool,
    pub directory_opus: bool,
    pub desktop360: bool,
    pub file_dialog: bool,
    pub xyplorer: bool,
}

impl Default for QuickLookAdapterSettings {
    fn default() -> Self {
        Self {
            total_commander: true,
            coodesker: true,
            one_commander: true,
            arke: true,
            directory_opus: true,
            desktop360: true,
            file_dialog: true,
            xyplorer: true,
        }
    }
}

/// 识别 Win32 控件类名是否属于文本输入或 IME 窗口（热路径零阻塞护栏）。
pub fn is_text_input_control_class(focus_class: &str) -> bool {
    if focus_class.is_empty() {
        return false;
    }
    let lower = focus_class.to_ascii_lowercase();
    lower == "edit"
        || lower.starts_with("richedit")
        || lower.contains("scintilla")
        || lower == "consolewindowclass"
        || lower == "ime"
        || lower.starts_with("msctfime")
        || lower == "combobox"
        || lower == "textbox"
        || lower == "thunderrt6textbox"
        || lower.starts_with("dopus.inlinerename")
        || lower == "dopus.fayt"
        || lower == "dopus.findfield"
        || lower == "dopus.searchfield"
        || lower == "dopus.commandfield"
}

/// 判断 UIA 焦点元素是否属于可编辑文本输入控件。
#[inline]
pub const fn is_uia_text_input_control(
    control_type_id: i32,
    has_editable_value_pattern: bool,
) -> bool {
    // UIA_EditControlTypeId=50004, UIA_DocumentControlTypeId=50030, UIA_ComboBoxControlTypeId=50003
    if control_type_id == 50004 || control_type_id == 50030 || control_type_id == 50003 {
        return true;
    }
    // 排除 ListItem(50007)/DataItem(50029)/TreeItem(50024)/List(50008)/DataGrid(50028)/Tree(50023)
    if has_editable_value_pattern
        && !matches!(
            control_type_id,
            50007 | 50029 | 50024 | 50008 | 50028 | 50023
        )
    {
        return true;
    }
    false
}

/// 解析 Total Commander 列表项显示名（剥离 Tab 列元数据与 `[Folder]` 方括号）。
pub fn parse_total_commander_item_name(raw_item_text: &str) -> Option<String> {
    let head = raw_item_text
        .split(['\t', '\r', '\n'])
        .next()
        .unwrap_or("")
        .trim();
    if head.is_empty() {
        return None;
    }
    let clean = if head.starts_with('[') && head.ends_with(']') && head.len() >= 2 {
        head[1..head.len() - 1].trim()
    } else {
        head
    };
    if clean.is_empty() || clean == "." || clean == ".." || clean.contains(['\\', '/']) {
        return None;
    }
    Some(clean.to_string())
}

/// 解析 OneCommander 列表项显示名（截断制表符列与非法文件名字符校验）。
pub fn parse_one_commander_item_name(raw_item_text: &str) -> Option<String> {
    let clean = raw_item_text
        .split(['\t', '\r', '\n'])
        .next()
        .unwrap_or("")
        .trim();
    if clean.is_empty()
        || clean == "."
        || clean == ".."
        || clean.contains(['\\', '/', ':', '*', '?', '<', '>', '|'])
    {
        return None;
    }
    Some(clean.to_string())
}

/// 解析 `#32770` 对话框面包屑栏文本中的本地/UNC 目录路径（兼容 `"地址: D:\\Docs"` 前缀）。
pub fn parse_dialog_breadcrumb_directory(raw: &str) -> Option<String> {
    let dir = extract_directory_from_file_manager_text(FileManagerKind::WindowsExplorer, raw);
    if dir.is_empty() { None } else { Some(dir) }
}

/// 解码 XYplorer `WM_COPYDATA` 原始回包字节（UTF-16LE 优先，兼容窄串回退）。
pub fn decode_xyplorer_reply_bytes(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    if !bytes.len().is_multiple_of(2) {
        return String::from_utf8_lossy(bytes)
            .trim_end_matches('\0')
            .to_string();
    }
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    let mut s = String::from_utf16_lossy(&units);
    while s.ends_with('\0') {
        s.pop();
    }
    s
}

/// 解析 XYplorer `WM_COPYDATA` `|` / 换行分隔的选中绝对路径列表。
pub fn parse_xyplorer_selected_items_reply(raw_reply: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in raw_reply.split(['|', '\r', '\n']) {
        let cleaned = clean_quoted_path_token(part);
        if cleaned.is_empty() || is_virtual_non_fs_path(&cleaned) {
            continue;
        }
        let norm = normalize_abs_fs_path(&cleaned);
        if !norm.is_empty() && !out.iter().any(|x: &String| x.eq_ignore_ascii_case(&norm)) {
            out.push(norm);
        }
    }
    out
}

fn clean_quoted_path_token(raw: &str) -> String {
    let mut s: String = raw
        .chars()
        .filter(|&c| {
            c != '\u{FEFF}'
                && c != '\u{200E}'
                && c != '\u{200F}'
                && !('\u{202A}'..='\u{202E}').contains(&c)
                && !('\u{2066}'..='\u{2069}').contains(&c)
        })
        .collect();
    s = s.trim().to_string();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s = s[1..s.len() - 1].trim().to_string();
    }
    s
}

fn is_virtual_non_fs_path(s: &str) -> bool {
    if s.is_empty() || s == "." || s == ".." {
        return true;
    }
    if s.starts_with('<') && s.ends_with('>') {
        return true;
    }
    let lower = fold_lower_str(s);
    lower.contains("://")
        || lower.starts_with("::")
        || lower.starts_with("shell:")
        || lower.starts_with("paper:")
        || lower.starts_with("catalog:")
        || lower.starts_with("branch:")
        || lower.starts_with("search:")
}

fn normalize_abs_fs_path(raw: &str) -> String {
    let norm = raw.replace('/', "\\");
    let b = norm.as_bytes();
    if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\' {
        return norm;
    }
    if b.len() >= 5 && b[0] == b'\\' && b[1] == b'\\' && b[2] != b'\\' {
        return norm;
    }
    String::new()
}

fn path_exists_safe(path: &str, prober: &dyn SafePathProber) -> bool {
    if path.is_empty() {
        return false;
    }
    let media = classify_path_media(path);
    if matches!(media, PathMediaClass::NetworkUnc | PathMediaClass::Wsl) {
        return has_valid_unc_share_syntax(path);
    }
    prober.probe(path, false).is_ok()
}

/// 在候选目录集合中按名称解析真实文件/快捷方式路径（严格经 `SafePathProber`）。
pub fn resolve_item_in_candidate_dirs(
    item_name: &str,
    candidate_dirs: &[String],
    prober: &dyn SafePathProber,
) -> Option<String> {
    let clean = item_name.trim();
    if clean.is_empty() || clean == "." || clean == ".." || candidate_dirs.is_empty() {
        return None;
    }

    // 1. 精确文件名/目录名
    for dir in candidate_dirs {
        let joined = Path::new(dir).join(clean).to_string_lossy().into_owned();
        if path_exists_safe(&joined, prober) {
            return Some(joined);
        }
    }

    // 2. `.lnk` / `.url` 隐含扩展名
    for dir in candidate_dirs {
        for ext in [".lnk", ".url"] {
            let cand = Path::new(dir)
                .join(format!("{clean}{ext}"))
                .to_string_lossy()
                .into_owned();
            if path_exists_safe(&cand, prober) {
                return Some(cand);
            }
        }
    }

    // 3. 隐藏已知文件扩展名时按 stem 扫描（有界 512 项）
    for dir in candidate_dirs {
        if !prober.probe(dir, false).is_accessible_directory() {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in rd.take(512).flatten() {
            let p = entry.path();
            if p.file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.eq_ignore_ascii_case(clean))
            {
                return Some(p.to_string_lossy().into_owned());
            }
        }
    }
    None
}

/// QuickLook 选中路径提供器（多态策略分发）。
pub struct QuickLookSelectionProvider {
    prober: Arc<dyn SafePathProber>,
    settings: Mutex<QuickLookAdapterSettings>,
}

impl Default for QuickLookSelectionProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl QuickLookSelectionProvider {
    pub fn new() -> Self {
        Self::with_prober(Arc::new(SystemSafePathProber))
    }

    pub fn with_prober(prober: Arc<dyn SafePathProber>) -> Self {
        Self {
            prober,
            settings: Mutex::new(QuickLookAdapterSettings::default()),
        }
    }

    pub fn set_settings(&self, settings: QuickLookAdapterSettings) {
        if let Ok(mut g) = self.settings.lock() {
            *g = settings;
        }
    }

    pub fn settings(&self) -> QuickLookAdapterSettings {
        self.settings
            .lock()
            .map(|g| *g)
            .unwrap_or_default()
    }

    /// 1000Hz 空格热路径极速前置判定（0 COM / 0 UIA / 0 磁盘 I/O）。
    pub fn can_handle_foreground_fast(&self) -> bool {
        #[cfg(windows)]
        {
            let settings = self.settings();
            win32_sel::can_handle_foreground_fast_win32(&settings)
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    /// 提取当前前台窗口的选中文件路径。
    pub fn resolve_selected_file_for_foreground(&self) -> QuickLookResolveResult {
        #[cfg(windows)]
        {
            use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
            let fg = unsafe { GetForegroundWindow() };
            if fg.0.is_null() {
                QuickLookResolveResult::default()
            } else {
                self.resolve_selected_file_for_window(fg.0 as usize)
            }
        }
        #[cfg(not(windows))]
        {
            QuickLookResolveResult::default()
        }
    }

    /// 提取指定窗口的选中文件路径。
    pub fn resolve_selected_file_for_window(&self, hwnd: usize) -> QuickLookResolveResult {
        if hwnd == 0 {
            return QuickLookResolveResult::default();
        }
        #[cfg(windows)]
        {
            let settings = self.settings();
            win32_sel::resolve_selected_file_for_window_win32(hwnd, &settings, &*self.prober)
        }
        #[cfg(not(windows))]
        {
            QuickLookResolveResult::default()
        }
    }
}

#[cfg(windows)]
mod win32_sel {
    use super::*;
    use std::ffi::c_void;
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::System::Com::{
        CLSCTX_ALL, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IServiceProvider,
    };
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationSelectionPattern, IUIAutomationValuePattern,
        UIA_AutomationIdPropertyId, UIA_ValuePatternId,
    };
    use windows::Win32::UI::Shell::{
        FOLDERID_Desktop, FOLDERID_PublicDesktop, IShellBrowser, IShellItemArray, IShellWindows,
        IWebBrowserApp, KNOWN_FOLDER_FLAG, SHGetKnownFolderPath, SID_STopLevelBrowser,
        SIGDN_FILESYSPATH, SVGIO_SELECTION, SWC_DESKTOP, SWFO_NEEDDISPATCH, ShellWindows,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumChildWindows, GA_ROOT, GUITHREADINFO, GetAncestor, GetDlgCtrlID, GetDlgItem,
        GetForegroundWindow, GetGUIThreadInfo, GetWindowLongPtrW,
        GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, SMTO_ABORTIFHUNG,
        SMTO_BLOCK, SendMessageTimeoutW,
    };
    use windows::core::{BOOL, BSTR, Interface};

    #[inline]
    fn bstr_to_string(b: &BSTR) -> String {
        String::from_utf16_lossy(b)
    }

    use crate::constants::{
        CTRL_ID_ADDRESS_EDIT, CTRL_ID_FILE_NAME_COMBO, CTRL_ID_FILE_NAME_EDIT,
        CTRL_ID_LOOK_IN_COMBO,
    };
    use crate::win32_tracker::win32_shared::{
        exchange_xyplorer_script_with_placeholder, get_class_name, get_process_name_from_window,
        query_arke_window_state, read_window_text_bounded, run_dopusrt_info_xml,
    };
    use crate::win32_tracker::{parse_dopus_listsel_xml, parse_dopus_paths_xml};

    const LB_GETCURSEL_MSG: u32 = 0x0188;
    const LB_GETTEXT_MSG: u32 = 0x0189;
    const LB_GETTEXTLEN_MSG: u32 = 0x018A;
    const LBS_OWNERDRAWFIXED_BIT: isize = 0x0010;
    const LBS_OWNERDRAWVARIABLE_BIT: isize = 0x0020;
    const LBS_HASSTRINGS_BIT: isize = 0x0040;
    const GUI_INMENUMODE_MASK: u32 = 0x0000_0004 | 0x0000_0010 | 0x0000_0008;

    struct ScopedSta(bool);
    impl ScopedSta {
        fn new() -> Self {
            let hr = unsafe {
                CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)
            };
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

    #[derive(Default)]
    struct FocusInfo {
        focus_hwnd: Option<HWND>,
        focus_class: String,
        has_caret: bool,
        in_menu_mode: bool,
    }

    fn collect_focus_info(fg_root: HWND) -> FocusInfo {
        let mut info = FocusInfo::default();
        let tid = unsafe { GetWindowThreadProcessId(fg_root, None) };
        let mut gti = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        let got = (tid != 0 && unsafe { GetGUIThreadInfo(tid, &mut gti).is_ok() })
            || unsafe { GetGUIThreadInfo(0, &mut gti).is_ok() };
        if got {
            info.has_caret = !gti.hwndCaret.0.is_null();
            info.in_menu_mode = (gti.flags.0 & GUI_INMENUMODE_MASK) != 0;
            if !gti.hwndFocus.0.is_null() {
                info.focus_hwnd = Some(gti.hwndFocus);
                info.focus_class = get_class_name(gti.hwndFocus);
            }
        }
        info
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

    fn query_focused_uia_snapshot(expand_candidates: bool) -> FocusedUiaSnap {
        let mut snap = FocusedUiaSnap::default();
        let _sta = ScopedSta::new();
        let Ok(uia) = (unsafe {
            CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
        }) else {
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
        snap.is_editable_text_input =
            is_uia_text_input_control(snap.control_type, has_editable_val);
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

        if let Ok(sel_pat) = (unsafe {
            focused.GetCurrentPatternAs::<IUIAutomationSelectionPattern>(
                windows::Win32::UI::Accessibility::UIA_SelectionPatternId,
            )
        }) && let Ok(items) = (unsafe { sel_pat.GetCurrentSelection() })
            && unsafe { items.Length() }.unwrap_or(0) > 0
            && let Ok(first) = (unsafe { items.GetElement(0) })
        {
            if let Ok(h) = unsafe { first.CurrentHelpText() } {
                push_unique_label(&mut snap.candidate_labels, &bstr_to_string(&h));
            }
            if let Ok(n) = unsafe { first.CurrentName() } {
                push_unique_label(&mut snap.candidate_labels, &bstr_to_string(&n));
            }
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

    fn get_known_folder_path(id: &windows::core::GUID) -> Option<String> {
        let raw = unsafe { SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAG(0), None) }.ok()?;
        let s = unsafe { raw.to_string() }.ok();
        unsafe { CoTaskMemFree(Some(raw.0.cast())) };
        s.filter(|p| !p.is_empty())
    }

    fn read_listbox_focused_text_bounded(lb_hwnd: HWND) -> Option<String> {
        if lb_hwnd.0.is_null() || !unsafe { IsWindow(Some(lb_hwnd)).as_bool() } {
            return None;
        }
        let style = unsafe {
            GetWindowLongPtrW(
                lb_hwnd,
                windows::Win32::UI::WindowsAndMessaging::GWL_STYLE,
            )
        };
        let is_owner_draw = (style & (LBS_OWNERDRAWFIXED_BIT | LBS_OWNERDRAWVARIABLE_BIT)) != 0;
        if is_owner_draw && (style & LBS_HASSTRINGS_BIT) == 0 {
            return None;
        }
        let mut cur_sel: usize = 0;
        let ok1 = unsafe {
            SendMessageTimeoutW(
                lb_hwnd,
                LB_GETCURSEL_MSG,
                windows::Win32::Foundation::WPARAM(0),
                LPARAM(0),
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                60,
                Some(&mut cur_sel),
            )
        };
        if ok1.0 == 0 || (cur_sel as isize) < 0 {
            return None;
        }
        let idx = cur_sel;
        let mut text_len: usize = 0;
        let ok2 = unsafe {
            SendMessageTimeoutW(
                lb_hwnd,
                LB_GETTEXTLEN_MSG,
                windows::Win32::Foundation::WPARAM(idx),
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
                windows::Win32::Foundation::WPARAM(idx),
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
        let target_browser: Option<IShellBrowser> = if is_desktop {
            let mut hwnd_desk = 0i32;
            let empty = VARIANT::default();
            unsafe {
                shell_windows
                    .FindWindowSW(&empty, &empty, SWC_DESKTOP, &mut hwnd_desk, SWFO_NEEDDISPATCH)
            }
            .ok()
            .and_then(|disp| disp.cast::<IServiceProvider>().ok())
            .and_then(|sp| unsafe { sp.QueryService::<IShellBrowser>(&SID_STopLevelBrowser) }.ok())
        } else {
            let count = unsafe { shell_windows.Count() }.unwrap_or(0);
            let mut found = None;
            for i in 0..count {
                let v = VARIANT::from(i);
                let Ok(disp) = (unsafe { shell_windows.Item(&v) }) else {
                    continue;
                };
                let Ok(app) = disp.cast::<IWebBrowserApp>() else {
                    continue;
                };
                let top_h = unsafe { app.HWND() }.map(|h| h.0 as usize).unwrap_or(0);
                if top_h != fg_root.0 as usize {
                    continue;
                }
                if let Ok(sp) = app.cast::<IServiceProvider>()
                    && let Ok(sb) =
                        (unsafe { sp.QueryService::<IShellBrowser>(&SID_STopLevelBrowser) })
                {
                    found = Some(sb);
                    break;
                }
            }
            found
        };

        let Some(browser) = target_browser else {
            return QuickLookResolveResult::default();
        };
        let Ok(view) = (unsafe { browser.QueryActiveShellView() }) else {
            return QuickLookResolveResult::default();
        };
        let Ok(sel_array) = (unsafe { view.GetItemObject::<IShellItemArray>(SVGIO_SELECTION) })
        else {
            return QuickLookResolveResult::default();
        };
        let count = unsafe { sel_array.GetCount() }.unwrap_or(0);
        if count == 0 {
            return QuickLookResolveResult::default();
        }
        let Ok(item) = (unsafe { sel_array.GetItemAt(0) }) else {
            return QuickLookResolveResult::default();
        };
        let Ok(pwstr) = (unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }) else {
            return QuickLookResolveResult::default();
        };
        let path_str = unsafe { pwstr.to_string() }.unwrap_or_default();
        unsafe { CoTaskMemFree(Some(pwstr.0.cast())) };
        if !path_str.is_empty() && path_exists_safe(&path_str, prober) {
            return QuickLookResolveResult {
                status: QuickLookResolveStatus::MatchedFile,
                file_path: path_str,
            };
        }
        QuickLookResolveResult::default()
    }

    fn resolve_file_dialog_selection(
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

        // 查找当前 #32770 目录（Breadcrumb Toolbar / Edit 41477 / 1137）与 Edit 1152/1148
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

        let mut current_dir = String::new();
        for tb in &refs.toolbars {
            let txt = read_window_text_bounded(*tb, 1024);
            if let Some(d) = parse_dialog_breadcrumb_directory(&txt)
                && prober.probe(&d, false).is_accessible_directory()
            {
                current_dir = d;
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
            }
        }

        let mut candidate_names = Vec::new();
        if !uia.name.is_empty() {
            candidate_names.push(uia.name.clone());
        }
        for lbl in &uia.candidate_labels {
            if !candidate_names.iter().any(|x| x == lbl) {
                candidate_names.push(lbl.clone());
            }
        }
        if let Some(e1152) = refs.edit_1152 {
            let raw = read_window_text_bounded(e1152, 1024);
            let clean = clean_quoted_path_token(&raw);
            if let Some(abs) = extract_existing_path_from_raw(&clean, prober) {
                return QuickLookResolveResult {
                    status: QuickLookResolveStatus::MatchedFile,
                    file_path: abs,
                };
            }
            if !clean.is_empty() {
                candidate_names.push(clean);
            }
        }

        if !current_dir.is_empty() {
            let dirs = vec![current_dir];
            for name in candidate_names {
                if let Some(hit) = resolve_item_in_candidate_dirs(&name, &dirs, prober) {
                    return QuickLookResolveResult {
                        status: QuickLookResolveStatus::MatchedFile,
                        file_path: hit,
                    };
                }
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

    fn resolve_total_commander_selection(
        fg_root: HWND,
        focus_hwnd: Option<HWND>,
        prober: &dyn SafePathProber,
    ) -> QuickLookResolveResult {
        // 提取活动面板路径（TPathPanel）
        struct PanelCtx<'a> {
            dir: String,
            prober: &'a dyn SafePathProber,
        }
        unsafe extern "system" fn cb(child: HWND, lparam: LPARAM) -> BOOL {
            let c = unsafe { &mut *(lparam.0 as *mut PanelCtx<'_>) };
            if !unsafe { IsWindowVisible(child).as_bool() } {
                return BOOL(1);
            }
            if get_class_name(child) == "TPathPanel" {
                let txt = read_window_text_bounded(child, 520);
                let dir =
                    extract_directory_from_file_manager_text(FileManagerKind::TotalCommander, &txt);
                if !dir.is_empty() && c.prober.probe(&dir, false).is_accessible_directory() {
                    c.dir = dir;
                    return BOOL(0);
                }
            }
            BOOL(1)
        }
        let mut pctx = PanelCtx {
            dir: String::new(),
            prober,
        };
        unsafe {
            let _ = EnumChildWindows(Some(fg_root), Some(cb), LPARAM(&mut pctx as *mut _ as isize));
        }
        if pctx.dir.is_empty() {
            return QuickLookResolveResult::default();
        }
        let dirs = vec![pctx.dir];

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
        let Ok(uia_inst) = (unsafe {
            CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
        }) else {
            return QuickLookResolveResult::default();
        };
        let Ok(root) = (unsafe { uia_inst.ElementFromHandle(fg_root) }) else {
            return QuickLookResolveResult::default();
        };
        let aid_var = VARIANT::from(BSTR::from("CurrentPathGet"));
        let Ok(cond) = (unsafe {
            uia_inst.CreatePropertyCondition(UIA_AutomationIdPropertyId, &aid_var)
        }) else {
            return QuickLookResolveResult::default();
        };
        let Ok(el) = (unsafe {
            root.FindFirst(
                windows::Win32::UI::Accessibility::TreeScope_Descendants,
                &cond,
            )
        }) else {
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
        if let Some(bytes) = exchange_xyplorer_script_with_placeholder(fg_root, |reply_hwnd| {
            format!(
                "::$r = get(\"SelectedItemsPathNames\", \"|\"); if ($r == \"\") {{ $r = <curitem>; }}; copydata {reply_hwnd}, \"$r\", 2;"
            )
        }) {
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
        QuickLookResolveResult::default()
    }

    fn resolve_arke_selection(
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

    fn resolve_desktop_overlay_or_generic(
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
        for raw in &uia.candidate_labels {
            if let Some(hit) = resolve_item_in_candidate_dirs(raw, &dirs, prober) {
                return QuickLookResolveResult {
                    status: QuickLookResolveStatus::MatchedFile,
                    file_path: hit,
                };
            }
        }
        QuickLookResolveResult::default()
    }

    fn is_coodesker_window(cls: &str, proc_name: &str) -> bool {
        let p = proc_name.to_ascii_lowercase();
        p == "coodesker.exe"
            || p == "coodesker64.exe"
            || p == "coodesker-x64.exe"
            || cls.to_ascii_lowercase().contains("coodesker")
            || cls.eq_ignore_ascii_case("_cls_desk_")
            || cls.eq_ignore_ascii_case("_cls_shellbrowser_")
    }

    fn is_desktop360_window(cls: &str, proc_name: &str) -> bool {
        let p = proc_name.to_ascii_lowercase();
        if p.starts_with("360desktop")
            || p.starts_with("360desk")
            || p.starts_with("desktopmgr")
            || p.starts_with("360safebox")
        {
            return true;
        }
        let c = cls.to_ascii_lowercase();
        c.contains("360desktop")
            || c.contains("360desk")
            || c.contains("q360desk")
            || c.contains("deskbox")
            || c.contains("desktopmgr")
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
        let focus = collect_focus_info(fg_root);
        if focus.has_caret || focus.in_menu_mode || is_text_input_control_class(&focus.focus_class)
        {
            return false;
        }
        let root_cls = get_class_name(fg_root);
        let proc_name = get_process_name_from_window(fg_root);
        let core_kind = FileManagerAdapterRegistry::identify_file_manager(&proc_name, &root_cls);

        if root_cls == "#32770" {
            return settings.file_dialog;
        }
        if matches!(
            root_cls.as_str(),
            "CabinetWClass" | "ExploreWClass" | "Progman" | "WorkerW"
        ) {
            return true;
        }
        if is_coodesker_window(&root_cls, &proc_name) {
            return settings.coodesker;
        }
        if is_desktop360_window(&root_cls, &proc_name) {
            return settings.desktop360;
        }
        match core_kind {
            CoreFileManagerKind::DirectoryOpus => settings.directory_opus,
            CoreFileManagerKind::TotalCommander => settings.total_commander,
            CoreFileManagerKind::OneCommander => settings.one_commander,
            CoreFileManagerKind::Arke => settings.arke,
            CoreFileManagerKind::Xyplorer => settings.xyplorer,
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
        let focus = collect_focus_info(fg_root);
        if focus.has_caret || focus.in_menu_mode || is_text_input_control_class(&focus.focus_class)
        {
            return QuickLookResolveResult::default();
        }

        let root_cls = get_class_name(fg_root);
        let proc_name = get_process_name_from_window(fg_root);
        let focus_proc = focus
            .focus_hwnd
            .map(get_process_name_from_window)
            .unwrap_or_default();

        if root_cls == "#32770" {
            if settings.file_dialog {
                return resolve_file_dialog_selection(fg_root, prober);
            }
            return QuickLookResolveResult::default();
        }

        if (settings.coodesker
            && (is_coodesker_window(&root_cls, &proc_name)
                || is_coodesker_window(&focus.focus_class, &focus_proc)))
            || (settings.desktop360
                && (is_desktop360_window(&root_cls, &proc_name)
                    || is_desktop360_window(&focus.focus_class, &focus_proc)))
        {
            return resolve_desktop_overlay_or_generic(fg_root, prober);
        }

        if matches!(
            root_cls.as_str(),
            "CabinetWClass" | "ExploreWClass" | "Progman" | "WorkerW"
        ) {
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
            _ => resolve_desktop_overlay_or_generic(fg_root, prober),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quicklook_parsers_and_text_input_guards_work_offline() {
        assert!(is_text_input_control_class("Edit"));
        assert!(is_text_input_control_class("dopus.inlinerename"));
        assert!(!is_text_input_control_class("SysListView32"));
        assert!(is_uia_text_input_control(50004, true));
        assert!(!is_uia_text_input_control(50007, true)); // ListItem

        assert_eq!(
            parse_total_commander_item_name("[Tools3000]\t<DIR>\t2026-10-01").as_deref(),
            Some("Tools3000")
        );
        assert_eq!(parse_total_commander_item_name("..\t<DIR>"), None);

        assert_eq!(
            parse_one_commander_item_name("report.pdf\t1.2 MB").as_deref(),
            Some("report.pdf")
        );
        assert_eq!(parse_one_commander_item_name("bad|name.txt"), None);

        assert_eq!(
            parse_dialog_breadcrumb_directory("地址: D:\\Projects\\Tools3000").as_deref(),
            Some(r"D:\Projects\Tools3000")
        );

        let reply = r#""D:\Docs\a.txt"|"D:\Docs\b.png"|shell:::{123}|<curitem>"#;
        assert_eq!(
            parse_xyplorer_selected_items_reply(reply),
            vec![r"D:\Docs\a.txt".to_string(), r"D:\Docs\b.png".to_string()]
        );

        // UTF-16LE decode
        let wide: Vec<u16> = "D:\\A.txt\0".encode_utf16().collect();
        let bytes: Vec<u8> = wide.iter().flat_map(|u| u.to_le_bytes()).collect();
        assert_eq!(decode_xyplorer_reply_bytes(&bytes), r"D:\A.txt");
    }

    #[test]
    fn quicklook_candidate_dir_resolver_handles_hidden_extensions_and_shortcuts() {
        let dir = std::env::temp_dir().join(format!(
            "t3k_ql_sel_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let doc = dir.join("design_spec.md");
        std::fs::write(&doc, b"# spec").unwrap();
        let lnk = dir.join("QuickApp.lnk");
        std::fs::write(&lnk, b"lnk").unwrap();

        let prober = SystemSafePathProber;
        let dirs = vec![dir.to_string_lossy().into_owned()];
        assert_eq!(
            resolve_item_in_candidate_dirs("design_spec.md", &dirs, &prober).as_deref(),
            Some(doc.to_string_lossy().as_ref())
        );
        assert_eq!(
            resolve_item_in_candidate_dirs("design_spec", &dirs, &prober).as_deref(),
            Some(doc.to_string_lossy().as_ref())
        );
        assert_eq!(
            resolve_item_in_candidate_dirs("QuickApp", &dirs, &prober).as_deref(),
            Some(lnk.to_string_lossy().as_ref())
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
