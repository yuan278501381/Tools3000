//! 非标准对话框（WPS / Qt / JetBrains）候选快筛、UIA 验证、搜索框排错、Edit 选择器、
//! 压缩包路径降级与第三方文件管理器地址栏文本清洗纯策略。

use crate::constants::{
    MAX_DIALOG_DPI_SCALE, MIN_DIALOG_DPI_SCALE, NON_STANDARD_DIALOG_MIN_LOGICAL_HEIGHT_DP,
    NON_STANDARD_DIALOG_MIN_LOGICAL_WIDTH_DP,
};
use crate::policy::{
    DialogHostCandidateSignals, DialogHostDescriptor, DialogHostKind, DialogMode,
    FileManagerKind, NonStandardDialogKind, NonStandardEditCandidate, NonStandardEditRole,
    NonStandardEditSelection, NonStandardUiaVerificationSignals, eq_ignore_case_invariant,
    fold_lower_str, normalize_dialog_ui_label, resolve_quick_jump_directory_candidate,
};

/// 识别可安全按需导航的非标准文件对话框候选。
pub fn classify_non_standard_dialog_candidate(
    class_name: &str,
    process_name: &str,
    has_owner_or_popup_style: bool,
) -> NonStandardDialogKind {
    if class_name.is_empty() || class_name == "#32770" {
        return NonStandardDialogKind::None;
    }
    let proc_base = process_name
        .rsplit_once(['\\', '/'])
        .map_or(process_name, |(_, f)| f);

    if class_name == "SunAwtDialog" {
        const JETBRAINS: &[&str] = &[
            "idea64.exe",
            "idea.exe",
            "pycharm64.exe",
            "pycharm.exe",
            "webstorm64.exe",
            "webstorm.exe",
            "clion64.exe",
            "clion.exe",
            "goland64.exe",
            "goland.exe",
            "rider64.exe",
            "rider.exe",
            "phpstorm64.exe",
            "rubymine64.exe",
            "datagrip64.exe",
            "studio64.exe",
        ];
        if JETBRAINS
            .iter()
            .any(|p| eq_ignore_case_invariant(proc_base, p))
        {
            return NonStandardDialogKind::JetBrainsFileDialog;
        }
    }

    if has_owner_or_popup_style
        && (class_name.starts_with("Qt5QWindow") || class_name.starts_with("Qt6QWindow"))
    {
        return NonStandardDialogKind::QtFileDialog;
    }
    NonStandardDialogKind::None
}

/// 判断进程名是否属于 WPS Office 套件。
pub fn is_wps_office_process_name(process_name: &str) -> bool {
    let base = process_name
        .rsplit_once(['\\', '/'])
        .map_or(process_name, |(_, f)| f);
    if base.is_empty() {
        return false;
    }
    const WPS_PROCS: &[&str] = &["wps.exe", "et.exe", "wpp.exe", "wpspdf.exe", "ksolaunch.exe"];
    WPS_PROCS.iter().any(|p| eq_ignore_case_invariant(base, p))
}

/// 判断类名是否命中 WPS 定制 Qt/自绘文件对话框类名。
pub fn is_wps_custom_file_dialog_class(class_name: &str) -> bool {
    if class_name.is_empty() || class_name == "#32770" {
        return false;
    }
    const EXCLUDED: &[&str] = &[
        "OpusApp",
        "XLMAIN",
        "PP12FrameClass",
        "ksolaunch",
        "Tooltips_class32",
        "SysShadow",
        "#32768",
        "ComboLBox",
        "IME",
        "MSCTFIME UI",
        "GHOST_WindowClass",
    ];
    if EXCLUDED
        .iter()
        .any(|ex| eq_ignore_case_invariant(class_name, ex))
    {
        return false;
    }
    let lower = fold_lower_str(class_name);
    if class_name.starts_with("Qt5QWindow")
        || class_name.starts_with("Qt6QWindow")
        || eq_ignore_case_invariant(class_name, "QWidget")
        || lower.contains("qwindow")
    {
        return true;
    }
    const TOKENS: &[&str] = &[
        "filedialog",
        "saveas",
        "opendialog",
        "kfile",
        "kxfile",
        "kwpsfile",
        "wpsfile",
        "ksave",
        "kopen",
    ];
    TOKENS.iter().any(|tok| lower.contains(tok))
}

/// WinEvent 热路径 0ms 类名快滤。
pub fn is_potential_non_standard_dialog_class_fast(class_name: &str) -> bool {
    if class_name.is_empty() || class_name == "#32770" {
        return false;
    }
    class_name == "SunAwtDialog" || is_wps_custom_file_dialog_class(class_name)
}

fn match_title_token(norm: &str, kw: &str) -> bool {
    if kw.is_empty() {
        return false;
    }
    let is_ascii_word = kw.is_ascii()
        && kw.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && kw.as_bytes().last().is_some_and(u8::is_ascii_alphanumeric);
    if !is_ascii_word {
        return norm.contains(kw);
    }
    let bytes = norm.as_bytes();
    let mut start = 0;
    while let Some(rel) = norm[start..].find(kw) {
        let pos = start + rel;
        let left_ok = pos == 0 || !bytes[pos - 1].is_ascii_alphanumeric();
        let end_pos = pos + kw.len();
        let right_ok = end_pos >= bytes.len() || !bytes[end_pos].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        start = pos + 1;
    }
    false
}

/// 校验非标准文件对话框窗口标题语义（正向语义 + 严格排除主文档与噪音弹窗）。
pub fn classify_non_standard_dialog_title_mode(window_title: &str) -> DialogMode {
    let norm = normalize_dialog_ui_label(window_title);
    if norm.is_empty() || norm.chars().count() > 64 {
        return DialogMode::Unknown;
    }
    if norm.contains(['?', '\u{FF1F}', '!', '\u{FF01}', '\u{3002}']) {
        return DialogMode::Unknown;
    }

    const NOISE: &[&str] = &[
        "wps office",
        "wps 文字",
        "wps 表格",
        "wps 演示",
        "wps pdf",
        "金山文档",
        "金山办公",
        "- wps",
        "\u{2014} wps",
        "microsoft word",
        "microsoft excel",
        "powerpoint",
        ".docx",
        ".doc",
        ".xlsx",
        ".xls",
        ".pptx",
        ".ppt",
        ".wps",
        ".et",
        ".dps",
        ".pdf",
        ".txt",
        ".rtf",
        ".csv",
        "设置",
        "設定",
        "选项",
        "選項",
        "偏好",
        "首选项",
        "settings",
        "preferences",
        "options",
        "config",
        "字体",
        "字型",
        "字體",
        "font",
        "打印",
        "列印",
        "print",
        "页面",
        "頁面",
        "page setup",
        "段落",
        "样式",
        "樣式",
        "页眉",
        "页脚",
        "水印",
        "边框",
        "超链接",
        "批注",
        "书签",
        "paragraph",
        "hyperlink",
        "watermark",
        "bookmark",
        "预览",
        "預覽",
        "preview",
        "查找",
        "替换",
        "替換",
        "取代",
        "find",
        "replace",
        "search",
        "关于",
        "關於",
        "about",
        "帮助",
        "幫助",
        "help",
        "模板",
        "範本",
        "template",
        "会员",
        "會員",
        "vip",
        "广告",
        "登录",
        "登入",
        "注册",
        "login",
        "sign in",
        "account",
        "upgrade",
        "更新",
        "升级",
        "提示",
        "警告",
        "错误",
        "錯誤",
        "确认",
        "確認",
        "通知",
        "消息",
        "notice",
        "warning",
        "error",
        "alert",
        "confirm",
        "prompt",
        "message",
        "属性",
        "屬性",
        "properties",
        "向导",
        "精靈",
        "wizard",
        "安装",
        "安裝",
        "install",
        "uninstall",
        "setup",
        "进度",
        "進度",
        "正在",
        "progress",
        "copying",
        "moving",
        "deleting",
        "密码",
        "密碼",
        "password",
        "加密",
        "解密",
        "encrypt",
        "历史版本",
        "版本历史",
        "回收站",
        "备份",
        "共享",
        "分享",
        "协作",
        "插入表格",
        "插入函数",
        "插入图表",
        "插入页码",
        "插入公式",
        "插入符号",
        "insert table",
        "insert function",
        "insert chart",
        "insert symbol",
    ];
    if NOISE.iter().any(|&kw| match_title_token(&norm, kw)) {
        return DialogMode::Unknown;
    }

    const PICK_FOLDER: &[&str] = &[
        "选择文件夹",
        "选择目录",
        "选择路径",
        "選擇資料夾",
        "選擇目錄",
        "select folder",
        "choose folder",
        "pick folder",
        "select directory",
        "choose directory",
        "browse for folder",
    ];
    if PICK_FOLDER.iter().any(|&kw| match_title_token(&norm, kw)) {
        return DialogMode::PickFolder;
    }

    const SAVE: &[&str] = &[
        "另存为",
        "另存新檔",
        "另存新档",
        "保存为",
        "保存副本",
        "保存文件",
        "保存",
        "儲存為",
        "儲存檔案",
        "儲存",
        "导出为",
        "导出",
        "匯出為",
        "匯出",
        "輸出",
        "save as",
        "save copy",
        "save file",
        "save to",
        "save",
        "export as",
        "export to",
        "export",
    ];
    if SAVE.iter().any(|&kw| match_title_token(&norm, kw)) {
        return DialogMode::SaveFile;
    }

    const OPEN: &[&str] = &[
        "打开文件",
        "打开本地文件",
        "打开",
        "開啟檔案",
        "開啟",
        "打開",
        "插入图片",
        "插入文件",
        "插入对象",
        "插入附件",
        "插入视频",
        "插入音频",
        "插入",
        "导入文件",
        "导入数据",
        "导入",
        "匯入檔案",
        "匯入",
        "选择文件",
        "选取文件",
        "選擇檔案",
        "選取檔案",
        "浏览文件",
        "浏览",
        "瀏覽檔案",
        "瀏覽",
        "open file",
        "open local",
        "open",
        "insert picture",
        "insert image",
        "insert file",
        "insert",
        "import file",
        "import",
        "select file",
        "choose file",
        "browse",
    ];
    if OPEN.iter().any(|&kw| match_title_token(&norm, kw)) {
        return DialogMode::OpenFile;
    }
    DialogMode::Unknown
}

/// 统一宿主候选快筛分类器。
pub fn classify_dialog_host_candidate(s: &DialogHostCandidateSignals) -> DialogHostDescriptor {
    let mut desc = DialogHostDescriptor::default();
    if s.class_name.is_empty() {
        return desc;
    }
    let is_wps = is_wps_office_process_name(&s.process_name);
    if s.class_name == "#32770" {
        desc.host_kind = DialogHostKind::StandardWin32;
        desc.is_wps_office = is_wps;
        desc.supports_ribbon_overlay = true;
        desc.supports_inline_search = true;
        return desc;
    }

    if !s.is_visible || s.is_minimized {
        return desc;
    }
    let safe_dpi = if s.dpi_scale.is_finite() && s.dpi_scale > 0.1 {
        s.dpi_scale.clamp(MIN_DIALOG_DPI_SCALE, MAX_DIALOG_DPI_SCALE)
    } else {
        1.0
    };
    let logical_w = s.width_px as f32 / safe_dpi;
    let logical_h = s.height_px as f32 / safe_dpi;
    if logical_w < NON_STANDARD_DIALOG_MIN_LOGICAL_WIDTH_DP
        || logical_h < NON_STANDARD_DIALOG_MIN_LOGICAL_HEIGHT_DP
    {
        return desc;
    }

    let title_mode = classify_non_standard_dialog_title_mode(&s.window_title);
    if title_mode == DialogMode::Unknown {
        return desc;
    }

    if is_wps && is_wps_custom_file_dialog_class(&s.class_name) {
        desc.host_kind = DialogHostKind::NonStandardOverlay;
        desc.non_standard_kind = NonStandardDialogKind::QtFileDialog;
        desc.inferred_mode = title_mode;
        desc.is_wps_office = true;
        desc.supports_ribbon_overlay = true;
        desc.supports_inline_search = true;
        desc.requires_async_uia_verification = true;
        return desc;
    }

    let ns_kind = classify_non_standard_dialog_candidate(
        &s.class_name,
        &s.process_name,
        s.has_owner_or_popup_style,
    );
    if ns_kind != NonStandardDialogKind::None {
        desc.host_kind = DialogHostKind::NonStandardOverlay;
        desc.non_standard_kind = ns_kind;
        desc.inferred_mode = title_mode;
        desc.supports_ribbon_overlay = true;
        desc.supports_inline_search = true;
        desc.requires_async_uia_verification = true;
    }
    desc
}

/// 验证异步 UIA 采集的非标窗口特征是否确认为本地可导航文件对话框。
pub fn verify_non_standard_dialog_uia_signals(s: &NonStandardUiaVerificationSignals) -> bool {
    if s.kind == NonStandardDialogKind::None || !s.has_button || !s.has_file_list_or_tree {
        return false;
    }
    let has_qualified_edit = s.best_edit.index >= 0 && s.best_edit.role != NonStandardEditRole::None;
    if s.kind == NonStandardDialogKind::JetBrainsFileDialog {
        return has_qualified_edit && s.best_edit.role == NonStandardEditRole::AddressBar;
    }
    if !has_qualified_edit && !(s.is_wps_office && s.has_breadcrumb_address_container) {
        return false;
    }
    if s.has_cloud_only_indicator
        && s.best_edit.role != NonStandardEditRole::AddressBar
        && !s.has_local_path_indicator
        && !s.has_breadcrumb_address_container
    {
        return false;
    }
    if s.is_wps_office
        && s.best_edit.role != NonStandardEditRole::AddressBar
        && !s.has_breadcrumb_address_container
        && !s.has_local_path_indicator
        && s.best_edit.score < 85
    {
        return false;
    }
    true
}

/// 校验浮层目标窗口类名一致性。
pub fn validate_overlay_target_window_class(
    target_non_standard_kind: NonStandardDialogKind,
    actual_class_name: &str,
    expected_class_name: &str,
) -> bool {
    if actual_class_name.is_empty() {
        return false;
    }
    if target_non_standard_kind == NonStandardDialogKind::None {
        return actual_class_name == "#32770";
    }
    expected_class_name.is_empty() || actual_class_name == expected_class_name
}

/// 判断字符串是否形如本地盘符路径或 UNC 共享路径。
pub fn looks_like_local_or_unc_path_text(raw: &str) -> bool {
    let s = raw.trim();
    let bytes = s.as_bytes();
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
    {
        return true;
    }
    bytes.len() >= 2 && bytes[0] == b'\\' && bytes[1] == b'\\'
}

/// 严格识别非标准对话框中的搜索/过滤框 (Issue #66)。
pub fn is_likely_search_or_filter_edit(c: &NonStandardEditCandidate) -> bool {
    let meta = format!(
        "{} {} {} {}",
        fold_lower_str(&c.name),
        fold_lower_str(&c.automation_id),
        fold_lower_str(&c.help_text),
        fold_lower_str(&c.class_name)
    );
    const SEARCH_KW: &[&str] = &[
        "search",
        "find",
        "filter",
        "query",
        "quicksearch",
        "搜索",
        "查找",
        "筛选",
        "检索",
        "过滤",
        "検索",
        "검색",
        "поиск",
        "buscar",
        "pesquisar",
    ];
    if SEARCH_KW.iter().any(|kw| meta.contains(kw)) {
        return true;
    }
    let has_path_val = looks_like_local_or_unc_path_text(&c.current_value);
    let has_explicit = [
        "filename",
        "file name",
        "file_name",
        "文件名",
        "address",
        "location",
        "地址",
        "路径",
    ]
    .iter()
    .any(|kw| meta.contains(kw));
    !has_path_val
        && !has_explicit
        && c.rel_center_y >= 0.0
        && c.rel_center_y < 0.34
        && c.rel_center_x > 0.58
        && c.rel_width > 0.0
        && c.rel_width < 0.42
}

/// 多维打分挑选非标准对话框「地址栏」或「底部文件名框」。
pub fn select_best_non_standard_edit_candidate(
    kind: NonStandardDialogKind,
    candidates: &[NonStandardEditCandidate],
) -> NonStandardEditSelection {
    let mut best_address = NonStandardEditSelection::default();
    let mut best_file_name = NonStandardEditSelection::default();

    for c in candidates {
        if c.index < 0 || is_likely_search_or_filter_edit(c) {
            continue;
        }
        let meta = format!(
            "{} {} {} {}",
            fold_lower_str(&c.name),
            fold_lower_str(&c.automation_id),
            fold_lower_str(&c.help_text),
            fold_lower_str(&c.class_name)
        );
        let has_path_val = looks_like_local_or_unc_path_text(&c.current_value);
        let is_file_name_semantic = [
            "filename",
            "file name",
            "file_name",
            "fileedit",
            "文件名",
            "保存为",
            "save as",
        ]
        .iter()
        .any(|kw| meta.contains(kw));
        let is_address_semantic = !is_file_name_semantic
            && [
                "address",
                "location",
                "look in",
                "lookin",
                "path",
                "地址",
                "路径",
                "位置",
                "当前目录",
            ]
            .iter()
            .any(|kw| meta.contains(kw));

        let has_geom = c.rel_center_y >= 0.0 && c.rel_center_x >= 0.0;
        let in_top_half = has_geom && c.rel_center_y < 0.48;
        let in_top_addr_zone = has_geom && c.rel_center_y < 0.38 && c.rel_center_x < 0.68;
        let in_bottom_zone = has_geom && c.rel_center_y >= 0.55;
        let in_deep_bottom = has_geom && c.rel_center_y >= 0.70;

        if kind == NonStandardDialogKind::JetBrainsFileDialog {
            let mut score = 20;
            if has_path_val {
                score += 120;
            }
            if is_address_semantic {
                score += 60;
            }
            if in_top_addr_zone {
                score += 25;
            } else if in_top_half {
                score += 10;
            }
            if c.rel_width >= 0.30 {
                score += 10;
            }
            if score > best_address.score {
                best_address = NonStandardEditSelection {
                    index: c.index,
                    role: NonStandardEditRole::AddressBar,
                    score,
                };
            }
            continue;
        }

        if (has_path_val && (!has_geom || in_top_half)) || is_address_semantic {
            let mut addr_score = 0;
            if has_path_val {
                addr_score += 140;
            }
            if is_address_semantic {
                addr_score += 115;
            }
            if in_top_addr_zone {
                addr_score += 25;
            } else if in_top_half {
                addr_score += 10;
            }
            if in_bottom_zone && !has_path_val {
                addr_score -= 60;
            }
            if c.rel_width >= 0.30 {
                addr_score += 10;
            }
            if c.has_keyboard_focus {
                addr_score += 15;
            }
            if addr_score > best_address.score {
                best_address = NonStandardEditSelection {
                    index: c.index,
                    role: NonStandardEditRole::AddressBar,
                    score: addr_score,
                };
            }
        }

        let mut file_score = 0;
        if is_file_name_semantic {
            file_score += 95;
        } else if ["file", "name", "文件", "名称"]
            .iter()
            .any(|kw| meta.contains(kw))
        {
            file_score += 45;
        }
        if in_bottom_zone {
            file_score += 70;
        }
        if in_deep_bottom {
            file_score += 20;
        }
        if has_geom && c.rel_center_y < 0.40 && !is_file_name_semantic {
            file_score -= 65;
        }
        if c.rel_width >= 0.25 {
            file_score += 15;
        }
        if !c.current_value.is_empty()
            && !has_path_val
            && !c.current_value.contains(['\\', '/'])
        {
            file_score += 25;
        }
        if file_score > best_file_name.score {
            best_file_name = NonStandardEditSelection {
                index: c.index,
                role: NonStandardEditRole::FileNameEdit,
                score: file_score,
            };
        }
    }

    if kind == NonStandardDialogKind::JetBrainsFileDialog {
        return if best_address.index >= 0 && best_address.score >= 20 {
            best_address
        } else {
            NonStandardEditSelection::default()
        };
    }
    if best_address.index >= 0 && best_address.score >= 90 {
        return best_address;
    }
    if best_file_name.index >= 0 && best_file_name.score >= 30 {
        return best_file_name;
    }
    NonStandardEditSelection::default()
}

/// 判断路径是否为常见压缩包扩展名。
pub fn is_archive_file_extension(path: &str) -> bool {
    let file_name = path.rsplit_once(['\\', '/']).map_or(path, |(_, f)| f);
    let Some((_, ext)) = file_name.rsplit_once('.') else {
        return false;
    };
    if ext.is_empty() || file_name.starts_with('.') && file_name.matches('.').count() == 1 {
        return false;
    }
    const ARCHIVE_EXTS: &[&str] = &[
        "rar", "zip", "7z", "tar", "gz", "bz2", "xz", "tgz", "tbz2", "txz", "zst", "iso", "cab",
        "jar", "arj", "lzh", "ace", "uue", "zipx", "rev", "001",
    ];
    ARCHIVE_EXTS
        .iter()
        .any(|e| ext.eq_ignore_ascii_case(e))
}

/// 若路径指向压缩包文件，安全降级返回其父目录。
pub fn downgrade_archive_path_to_parent_dir(candidate_path: &str) -> String {
    if candidate_path.is_empty() {
        return String::new();
    }
    if !is_archive_file_extension(candidate_path) {
        return candidate_path.to_string();
    }
    resolve_quick_jump_directory_candidate(candidate_path, false, true).unwrap_or_default()
}

/// 从第三方文件管理器路径栏/标题栏原始文本中清洗并提取本地盘符或 UNC 目录路径。
pub fn extract_directory_from_file_manager_text(kind: FileManagerKind, raw_text: &str) -> String {
    if raw_text.is_empty() {
        return String::new();
    }
    let mut s = String::with_capacity(raw_text.len());
    for ch in raw_text.chars() {
        if matches!(
            ch,
            '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
        ) {
            continue;
        }
        if ch == '\r' || ch == '\n' {
            break;
        }
        s.push(ch);
    }
    let mut s = s.trim().to_string();
    if s.is_empty() {
        return String::new();
    }

    if kind == FileManagerKind::TotalCommander {
        while s.ends_with('>') || s.ends_with(char::is_whitespace) {
            s.pop();
        }
        for suffix in ["\\*.*", "*.*", "\\*"] {
            if let Some(stripped) = s.strip_suffix(suffix) {
                s = stripped.to_string();
                break;
            }
        }
    }

    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s = s[1..s.len() - 1].trim().to_string();
    }

    let bytes = s.as_bytes();
    let mut start_pos: Option<usize> = None;
    for i in 0..bytes.len().saturating_sub(2) {
        if bytes[i].is_ascii_alphabetic()
            && bytes[i + 1] == b':'
            && (bytes[i + 2] == b'\\' || bytes[i + 2] == b'/')
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
        {
            start_pos = Some(i);
            break;
        }
    }
    if start_pos.is_none()
        && let Some(unc_pos) = s.find(r"\\")
        && unc_pos + 3 < bytes.len()
        && bytes[unc_pos + 2] != b'\\'
    {
        start_pos = Some(unc_pos);
    }

    let Some(start) = start_pos else {
        if bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            return format!("{s}\\");
        }
        return String::new();
    };

    let mut candidate = s[start..].to_string();
    const SUFFIXES: &[&str] = &[
        " - XYplorer",
        " - Directory Opus",
        " - Total Commander",
        " - OneCommander",
        " - Files",
        " - RustyFiles",
        " \u{2014} RustyFiles",
        " \u{2013} RustyFiles",
        " | RustyFiles",
        " - FreeCommander",
        " - Q-Dir",
        " - WinRAR",
    ];
    for sep in SUFFIXES {
        if let Some(pos) = candidate.find(sep) {
            candidate.truncate(pos);
        }
    }
    candidate = candidate.trim().to_string();

    if start > 0 {
        let prev = bytes[start - 1];
        for (open, close) in [(b'(', ')'), (b'[', ']')] {
            if prev == open {
                while candidate.ends_with(close) {
                    let balance: i32 = candidate
                        .chars()
                        .map(|c| {
                            if c == open as char {
                                1
                            } else if c == close {
                                -1
                            } else {
                                0
                            }
                        })
                        .sum();
                    if balance < 0 {
                        candidate.pop();
                        candidate = candidate.trim().to_string();
                    } else {
                        break;
                    }
                }
            }
        }
    }

    candidate = candidate.replace('/', "\\");
    while candidate.len() > 3 && candidate.ends_with('\\') {
        candidate.pop();
    }
    let cb = candidate.as_bytes();
    if cb.len() == 2 && cb[0].is_ascii_alphabetic() && cb[1] == b':' {
        candidate.push('\\');
    }
    if kind == FileManagerKind::WinRar && is_archive_file_extension(&candidate) {
        let parent = downgrade_archive_path_to_parent_dir(&candidate);
        if !parent.is_empty() {
            return parent;
        }
    }
    candidate
}

