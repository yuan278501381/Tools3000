//! 空格快速预览 (QuickLook) 多文件管理器 / 桌面 / 对话框选中项策略分发引擎 (`selection_provider.rs`)。
//!
//! 严格对照原 C++ `src/core/utils/QuickLookSelectionProvider.cpp`、`QuickLookDialogPolicy.h`、
//! `WinUtils.cpp` 与 `XyplorerIntegrationClient.cpp`：
//! - 多态策略分发覆盖：Windows Explorer / Win11 多标签 / 桌面、`#32770` 文件对话框、Directory Opus
//!   (`dopusrt /info listsel`)、Total Commander 活动面板、OneCommander、Arke、XYplorer (`WM_COPYDATA`)、
//!   酷呆桌面防串台 / 360 桌面助手（排除 360 浏览器）；
//! - 100% 路径存在性探测经 `SafePathProber`（0 裸 `GetFileAttributesW` / `SHGetFileInfoW`）；
//! - 严格遵守文本输入框 / 全量中文 IME / 焦点双检 / 跨树外焦 / 5 类列表白名单与可见行内 `Edit` 护栏。

mod guards;
#[cfg(windows)]
mod adapters;

use std::path::Path;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use t3k_system::safe_path::{PathMediaClass, classify_path_media, has_valid_unc_share_syntax};

use crate::policy::{FileManagerKind, extract_directory_from_file_manager_text, fold_lower_str};
use crate::tracker::{SafePathProber, SystemSafePathProber};

pub use guards::{
    DialogKnownFolderKind, does_absolute_path_match_focused_item, evaluate_dopus_fast_path,
    evaluate_file_dialog_fast_path, evaluate_totalcmd_fast_path, evaluate_xyplorer_fast_path,
    is_blocking_caret_window, is_coodesker_window, is_desktop360_window,
    is_dopus_non_list_control_class, is_explorer_list_focus_class, is_text_input_control_class,
    is_valid_single_dialog_item_name, match_dialog_known_folder_alias,
    select_best_dialog_item_name, strip_dialog_breadcrumb_prefix,
};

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

/// 检测给定桌面根窗口（`Progman`/`WorkerW`）是否被酷呆桌面 (`_cls_desk_`/`_cls_shellbrowser_`) 接管。
pub fn is_coodesker_desktop_takeover(hwnd: usize) -> bool {
    if hwnd == 0 {
        return false;
    }
    #[cfg(windows)]
    {
        adapters::is_desktop_taken_over_by_coodesker(windows::Win32::Foundation::HWND(
            hwnd as *mut std::ffi::c_void,
        ))
    }
    #[cfg(not(windows))]
    {
        false
    }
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

pub(crate) fn clean_quoted_path_token(raw: &str) -> String {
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

pub(crate) fn normalize_abs_fs_path(raw: &str) -> String {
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

pub(crate) fn path_exists_safe(path: &str, prober: &dyn SafePathProber) -> bool {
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
        self.settings.lock().map(|g| *g).unwrap_or_default()
    }

    /// 1000Hz 空格热路径极速前置判定（0 COM / 0 UIA / 0 磁盘 I/O）。
    pub fn can_handle_foreground_fast(&self) -> bool {
        #[cfg(windows)]
        {
            let settings = self.settings();
            adapters::can_handle_foreground_fast_win32(&settings)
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
            adapters::resolve_selected_file_for_window_win32(hwnd, &settings, &*self.prober)
        }
        #[cfg(not(windows))]
        {
            QuickLookResolveResult::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quicklook_parsers_and_full_ime_and_fast_path_guards_work_offline() {
        // 全量文本输入与中文 IME 类名拦截
        for cls in [
            "Edit",
            "TEdit",
            "TMemo",
            "TInplaceEdit",
            "TComboBox",
            "ComboBoxEx32",
            "AutoSuggestBox",
            "SearchEditBoxWrapperClass",
            "Windows.UI.Input.InputSite.WindowClass",
            "Microsoft.UI.Content.DesktopChildSiteBridge",
            "Default IME",
            "CiceroUIWndFrame",
            "SoPY_Comp",
            "Sogou_Candidate",
            "WeType_Candidate",
            "BaiduIME_Comp",
            "QQPinyin_Wnd",
            "iFlyIME_Panel",
            "WeaselCandidate",
            "dopus.inlinerename",
        ] {
            assert!(
                is_text_input_control_class(cls),
                "expected text/IME guard to block {cls}"
            );
        }
        assert!(!is_text_input_control_class("SysListView32"));
        assert!(is_uia_text_input_control(50004, true));
        assert!(!is_uia_text_input_control(50007, true));

        // 5 类窗口热路径列表白名单验证
        assert!(evaluate_file_dialog_fast_path(
            "#32770",
            "DirectUIHWND",
            &["SHELLDLL_DefView", "DUIViewWndClassName"],
            false,
            false
        ));
        assert!(!evaluate_file_dialog_fast_path(
            "#32770",
            "Button",
            &["#32770"],
            false,
            false
        ));
        assert!(!evaluate_file_dialog_fast_path(
            "#32770",
            "SysTreeView32",
            &["NamespaceTreeControl"],
            false,
            false
        ));
        assert!(evaluate_dopus_fast_path(
            "dopus.lister",
            "dopus.exe",
            "dopus.filedisplay",
            false,
            false
        ));
        assert!(!evaluate_dopus_fast_path(
            "dopus.lister",
            "dopus.exe",
            "dopus.tree",
            false,
            false
        ));
        assert!(evaluate_totalcmd_fast_path(
            "TTOTAL_CMD",
            "totalcmd64.exe",
            "TMyListBox",
            false,
            false
        ));
        assert!(!evaluate_totalcmd_fast_path(
            "TTOTAL_CMD",
            "totalcmd64.exe",
            "TEdit",
            false,
            false
        ));
        assert!(evaluate_xyplorer_fast_path(
            "ThunderRT6FormDC",
            "xyplorer.exe",
            "SysListView32",
            false,
            false
        ));
        assert!(!evaluate_xyplorer_fast_path(
            "ThunderRT6FormDC",
            "xyplorer.exe",
            "SysTreeView32",
            false,
            false
        ));

        // 360 桌面排除 360 浏览器
        assert!(!is_desktop360_window("Chrome_WidgetWin_1", "360se.exe"));
        assert!(!is_desktop360_window("Chrome_WidgetWin_1", "360chrome.exe"));
        assert!(is_desktop360_window("DeskBoxWnd", "360desktop.exe"));

        // 防另存为框旧文本污染裁决
        assert_eq!(select_best_dialog_item_name("photo", "photo.png"), "photo.png");
        assert_eq!(
            select_best_dialog_item_name("report.docx", "stale_old_file.pdf"),
            "report.docx"
        );
        assert!(!does_absolute_path_match_focused_item(
            r"D:\Old\stale.pdf",
            "new_selected.txt"
        ));
        assert!(does_absolute_path_match_focused_item(
            r"D:\Dir\report.pdf",
            "report"
        ));

        // 已知特殊文件夹别名
        assert_eq!(
            match_dialog_known_folder_alias(&strip_dialog_breadcrumb_prefix("地址: 桌面")),
            DialogKnownFolderKind::Desktop
        );
        assert_eq!(
            match_dialog_known_folder_alias("Downloads"),
            DialogKnownFolderKind::Downloads
        );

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
