//! QuickLook 选区提供器纯策略护栏与路径裁决子模块（100% 离线可测，零 Win32 依赖）。
//!
//! 严格对齐 `main:src/core/utils/WinUtils.cpp:901-951`、`QuickLookDialogPolicy.h:184-260` 与
//! `QuickLookSelectionProvider.cpp:968-1085,1369-1386,1575-1645,1992-2014`。

use std::path::Path;

use crate::policy::fold_lower_str;

/// 识别 Win32 控件类名是否属于文本输入或中文/系统 IME 窗口（热路径零阻塞护栏）。
/// 1:1 对齐 `main:src/core/utils/WinUtils.cpp:901-951`。
pub fn is_text_input_control_class(focus_class: &str) -> bool {
    if focus_class.is_empty() {
        return false;
    }
    let lower = focus_class.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "edit"
            | "tedit"
            | "tmemo"
            | "tinplaceedit"
            | "tcombobox"
            | "combobox"
            | "comboboxex32"
            | "autosuggestbox"
            | "searcheditboxwrapperclass"
            | "richeditd2dpt"
            | "richedit20w"
            | "richedit20a"
            | "richedit50w"
            | "windows.ui.input.inputsite.windowclass"
            | "microsoft.ui.content.desktopchildsitebridge"
            | "consolewindowclass"
            | "textbox"
            | "thunderrt6textbox"
            | "ime"
            | "default ime"
            | "msctfime ui"
            | "cicerouiwndframe"
            | "sopy_comp"
            | "sopy_status"
            | "weasel"
            | "dopus.fayt"
            | "dopus.findfield"
            | "dopus.searchfield"
            | "dopus.commandfield"
    ) {
        return true;
    }

    const SUBSTRINGS: &[&str] = &[
        "richedit",
        "textbox",
        "combobox",
        "searchbox",
        "inputsite",
        "desktopchildsitebridge",
        "inplaceedit",
        "scintilla",
        "msctfime",
        "cicerouiwnd",
        "sopy_",
        "sogou_",
        "wetype",
        "baiduime",
        "qqpy",
        "qqpinyin",
        "iflyime",
        "weaselpanel",
        "weaselcandidate",
        "candidatewnd",
        "candidatewindow",
        "compositionwnd",
        "compositionwindow",
        "dopus.inlinerename",
    ];
    SUBSTRINGS.iter().any(|s| lower.contains(s))
}

/// 判定是否为禁止放行的 `#32770` 文件对话框祖先控件类名。
fn is_forbidden_dialog_ancestor_class(cls: &str) -> bool {
    let lower = cls.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "combobox"
            | "comboboxex32"
            | "systreeview32"
            | "toolbarwindow32"
            | "travelband"
            | "address band root"
            | "universal search band"
            | "searcheditboxwrapperclass"
            | "autosuggestbox"
            | "desktopwindowxamlsource"
            | "rebarwindow32"
    ) || lower.contains("searchbox")
        || lower.contains("inputsite")
}

/// `#32770` 标准文件对话框 1000Hz 热路径纯策略裁决（对齐 `main:QuickLookDialogPolicy.h:184-260`）。
pub fn evaluate_file_dialog_fast_path(
    root_class: &str,
    focus_class: &str,
    ancestor_classes: &[&str],
    has_caret: bool,
    in_menu_mode: bool,
) -> bool {
    if root_class != "#32770" || has_caret || in_menu_mode || focus_class.is_empty() {
        return false;
    }
    if is_text_input_control_class(focus_class) {
        return false;
    }
    let lower = focus_class.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "systreeview32"
            | "button"
            | "toolbarwindow32"
            | "desktopwindowxamlsource"
            | "rebarwindow32"
    ) {
        return false;
    }

    if focus_class.eq_ignore_ascii_case("SHELLDLL_DefView") {
        return !ancestor_classes
            .iter()
            .any(|anc| is_forbidden_dialog_ancestor_class(anc));
    }

    if !focus_class.eq_ignore_ascii_case("DirectUIHWND")
        && !focus_class.eq_ignore_ascii_case("SysListView32")
    {
        return false;
    }

    let mut under_def_view = false;
    for anc in ancestor_classes {
        if is_forbidden_dialog_ancestor_class(anc) {
            return false;
        }
        if anc.eq_ignore_ascii_case("SHELLDLL_DefView") {
            under_def_view = true;
        }
    }
    under_def_view
}

/// Explorer / 桌面热路径列表焦点白名单裁决。
pub fn is_explorer_list_focus_class(focus_class: &str) -> bool {
    if focus_class.is_empty() {
        return true;
    }
    if is_text_input_control_class(focus_class) {
        return false;
    }
    let lower = focus_class.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "directuihwnd"
            | "syslistview32"
            | "shelldll_defview"
            | "uiitemsview"
            | "cabinetwclass"
            | "explorewclass"
            | "progman"
            | "workerw"
            | "shelltabwindowclass"
    )
}

/// Directory Opus 非文件列表控件排除判定（排除目录树、路径栏、工具栏、行内编辑等）。
pub fn is_dopus_non_list_control_class(focus_class: &str) -> bool {
    let lower = focus_class.to_ascii_lowercase();
    is_text_input_control_class(focus_class)
        || lower.starts_with("dopus.tree")
        || lower.starts_with("dopus.path")
        || lower == "dopus.breadcrumbs"
        || lower.starts_with("dopus.toolbar")
        || lower.starts_with("dopus.menubar")
        || lower.starts_with("dopus.status")
        || lower.starts_with("dopus.tab")
        || lower == "systreeview32"
        || lower == "button"
}

/// Directory Opus 文件列表白名单热路径判定（对齐 `main:QuickLookSelectionProvider.cpp:1992-2014`）。
pub fn evaluate_dopus_fast_path(
    root_class: &str,
    process_name_lower: &str,
    focus_class: &str,
    has_caret: bool,
    in_menu_mode: bool,
) -> bool {
    if has_caret || in_menu_mode {
        return false;
    }
    let is_dopus = root_class.eq_ignore_ascii_case("dopus.lister")
        || process_name_lower == "dopus.exe";
    if !is_dopus || focus_class.is_empty() || is_dopus_non_list_control_class(focus_class) {
        return false;
    }
    let lower = focus_class.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "dopus.filedisplay"
            | "dopus.filedisplaycontainer"
            | "dopus.viewpane"
            | "dopus.lister"
    )
}

/// Total Commander 文件列表白名单热路径判定（仅放行 `TMyListBox`/`LCLListBox`/`TStringGrid`）。
pub fn evaluate_totalcmd_fast_path(
    root_class: &str,
    process_name_lower: &str,
    focus_class: &str,
    has_caret: bool,
    in_menu_mode: bool,
) -> bool {
    if has_caret || in_menu_mode {
        return false;
    }
    let is_tc = root_class.eq_ignore_ascii_case("TTOTAL_CMD")
        || process_name_lower == "totalcmd.exe"
        || process_name_lower == "totalcmd64.exe";
    if !is_tc || focus_class.is_empty() || is_text_input_control_class(focus_class) {
        return false;
    }
    focus_class.eq_ignore_ascii_case("TMyListBox")
        || focus_class.eq_ignore_ascii_case("LCLListBox")
        || focus_class.eq_ignore_ascii_case("TStringGrid")
}

/// XYplorer 文件列表白名单热路径判定（限主窗口类与文件列表类，排除文本框与目录树）。
pub fn evaluate_xyplorer_fast_path(
    root_class: &str,
    process_name_lower: &str,
    focus_class: &str,
    has_caret: bool,
    in_menu_mode: bool,
) -> bool {
    if has_caret || in_menu_mode {
        return false;
    }
    let is_xy = root_class.eq_ignore_ascii_case("ThunderRT6FormDC")
        && (process_name_lower.is_empty() || process_name_lower == "xyplorer.exe");
    if !is_xy || is_text_input_control_class(focus_class) {
        return false;
    }
    if focus_class.is_empty() {
        return true;
    }
    let lower = focus_class.to_ascii_lowercase();
    if lower == "systreeview32"
        || lower == "thunderrt6combobox"
        || lower == "thunderrt6commandbutton"
        || lower == "button"
        || lower == "toolbarwindow32"
    {
        return false;
    }
    lower == "syslistview32"
        || lower == "thunderrt6usercontrol"
        || lower == "thunderrt6usercontroldc"
        || lower == "thunderrt6pictureboxdc"
        || lower == "thunderrt6formdc"
}

/// 判定是否为 360 桌面助手窗口（严格排除 `360se.exe`/`360chrome.exe` 等浏览器进程！）。
pub fn is_desktop360_window(cls: &str, proc_name: &str) -> bool {
    let p = proc_name.to_ascii_lowercase();
    if matches!(
        p.as_str(),
        "360se.exe" | "360chrome.exe" | "360chromex.exe" | "360browser.exe"
    ) {
        return false;
    }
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

/// 判定是否为酷呆桌面窗口或托管子层类名。
pub fn is_coodesker_window(cls: &str, proc_name: &str) -> bool {
    let p = proc_name.to_ascii_lowercase();
    p == "coodesker.exe"
        || p == "coodesker64.exe"
        || p == "coodesker-x64.exe"
        || cls.to_ascii_lowercase().contains("coodesker")
        || cls.eq_ignore_ascii_case("_cls_desk_")
        || cls.eq_ignore_ascii_case("_cls_shellbrowser_")
}

/// 判定 Caret 窗口是否真正构成活跃文本输入阻塞（须存在、可见、且归属当前焦点窗）。
pub const fn is_blocking_caret_window(
    has_caret_hwnd: bool,
    caret_visible: bool,
    has_focus_hwnd: bool,
    caret_belongs_to_focus: bool,
) -> bool {
    if !has_caret_hwnd || !caret_visible {
        return false;
    }
    !has_focus_hwnd || caret_belongs_to_focus
}

/// 已知系统特殊文件夹别名分类（供 `#32770` 面包屑解析使用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogKnownFolderKind {
    None,
    Desktop,
    Documents,
    Downloads,
    Pictures,
    Music,
    Videos,
    Profile,
}

/// 匹配 `#32770` 面包屑特殊目录名（覆盖中英文常见名称）。
pub fn match_dialog_known_folder_alias(raw_name: &str) -> DialogKnownFolderKind {
    let lower = fold_lower_str(raw_name.trim());
    match lower.as_str() {
        "桌面" | "desktop" => DialogKnownFolderKind::Desktop,
        "文档" | "我的文档" | "documents" | "my documents" => DialogKnownFolderKind::Documents,
        "下载" | "downloads" => DialogKnownFolderKind::Downloads,
        "图片" | "我的图片" | "pictures" | "my pictures" => DialogKnownFolderKind::Pictures,
        "音乐" | "我的音乐" | "music" | "my music" => DialogKnownFolderKind::Music,
        "视频" | "我的视频" | "videos" | "my videos" => DialogKnownFolderKind::Videos,
        _ => DialogKnownFolderKind::None,
    }
}

/// 剥离 `#32770` 面包屑前缀（如 `"地址: 桌面"` -> `"桌面"`），避免误截盘符冒号。
pub fn strip_dialog_breadcrumb_prefix(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let b = trimmed.as_bytes();
    if (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':') || trimmed.starts_with(r"\\") {
        return trimmed.to_string();
    }
    if let Some(idx) = trimmed.find(':').or_else(|| trimmed.find('：')) {
        let sep_len = if trimmed[idx..].starts_with('：') {
            '：'.len_utf8()
        } else {
            1
        };
        let rest = trimmed[idx + sep_len..].trim();
        if !rest.is_empty() {
            return rest.to_string();
        }
    }
    trimmed.to_string()
}

/// 校验单个文件/目录名候选是否合法（防止非法列文本触发编辑框污染）。
pub fn is_valid_single_dialog_item_name(name: &str) -> bool {
    let s = name.trim();
    !s.is_empty()
        && s != "."
        && s != ".."
        && !s.contains(['\\', '/', ':', '*', '?', '<', '>', '|', '\r', '\n', '\t'])
}

/// 防另存为框旧文本污染裁决（对齐 `main:QuickLookDialogPolicy.h`）：
/// - 若 `focused_item` 为空，返回 `edit_candidate`（仅限合法单文件名）；
/// - 若 `focused_item` 非空：仅当 `edit_candidate` 与 `focused_item` 同名，或 `focused_item` 无扩展名且
///   `edit_candidate` 为 `<focused_item>.<ext>` 时才采纳 `edit_candidate`，否则死守 `focused_item`！
pub fn select_best_dialog_item_name(focused_item: &str, edit_candidate: &str) -> String {
    let focus = focused_item.trim();
    let edit = edit_candidate.trim();
    if focus.is_empty() {
        return if is_valid_single_dialog_item_name(edit) {
            edit.to_string()
        } else {
            String::new()
        };
    }
    if edit.is_empty() || !is_valid_single_dialog_item_name(edit) {
        return focus.to_string();
    }
    if edit.eq_ignore_ascii_case(focus) {
        return edit.to_string();
    }
    // 隐藏扩展名场景：列表显示 "report"，编辑框自动填入 "report.pdf"
    if let Some(stem) = Path::new(edit).file_stem().and_then(|s| s.to_str())
        && stem.eq_ignore_ascii_case(focus)
    {
        return edit.to_string();
    }
    focus.to_string()
}

/// 判断编辑框中绝对路径是否与当前列表焦点项一致（防止另存为框残留旧绝对路径覆盖新选中项）。
pub fn does_absolute_path_match_focused_item(abs_path: &str, focused_item: &str) -> bool {
    let focus = focused_item.trim();
    if focus.is_empty() {
        return true;
    }
    let p = Path::new(abs_path);
    if let Some(fname) = p.file_name().and_then(|s| s.to_str())
        && fname.eq_ignore_ascii_case(focus)
    {
        return true;
    }
    if let Some(stem) = p.file_stem().and_then(|s| s.to_str())
        && stem.eq_ignore_ascii_case(focus)
    {
        return true;
    }
    false
}
