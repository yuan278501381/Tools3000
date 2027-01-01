//! 对话框识别、排除名单、负坐标混合 DPI 丝带浮层定位、三明治自动同步与直接键入纯策略引擎。
//!
//! 严格对照原 C++ `src/dialog/DialogEventAndLayoutPolicy.h` 完整移植，
//! 零 Win32 句柄阻塞、100% 支持负坐标多屏与混合 DPI、可离线全覆盖单测。

use serde::{Deserialize, Serialize};

use crate::constants::{
    AUTO_SWITCH_MAX_WINDOW_MS, AUTO_SWITCH_OWNER_REDIRECT_GRACE_MS, CHILDID_SELF,
    EVENT_OBJECT_INVOKED, MAX_DIALOG_DPI_SCALE, MIN_DIALOG_DPI_SCALE, RIBBON_BOTTOM_GAP_DP,
    RIBBON_BOTTOM_SIDE_MARGIN_DP, RIBBON_MIN_AVAILABLE_WIDTH_DP, RIBBON_TOP_LEFT_RESERVE_DP,
    RIBBON_TOP_OFFSET_DP, RIBBON_TOP_RIGHT_RESERVE_DP,
};

/// 物理屏幕矩形（支持多屏负坐标）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl ScreenRect {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    #[inline]
    pub const fn width(&self) -> i32 {
        self.right - self.left
    }

    #[inline]
    pub const fn height(&self) -> i32 {
        self.bottom - self.top
    }
}

/// 文件对话框架构 MECE 分类。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DialogArchitecture {
    #[default]
    Unknown = 0,
    ModernIFileDialog = 1,
    LegacyExplorer = 2,
    ClassicOpenFileName = 3,
    BrowseForFolder = 4,
    CustomExtractPathDialog = 5,
}

/// 文件对话框业务模式 3 类分类（无法明确时保持 Unknown，按最安全模式处理）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DialogMode {
    #[default]
    Unknown = 0,
    OpenFile = 1,
    SaveFile = 2,
    PickFolder = 3,
}

/// 文件对话框宿主分类策略抽象。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DialogHostKind {
    #[default]
    None = 0,
    StandardWin32 = 1,
    NonStandardOverlay = 2,
}

/// 支持读取当前目录的文件管理器类型（策略路由）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileManagerKind {
    #[default]
    None = 0,
    WindowsExplorer = 1,
    TotalCommander = 2,
    DirectoryOpus = 3,
    Xyplorer = 4,
    QDir = 5,
    ModernThirdParty = 6,
    Arke = 7,
    OneCommander = 8,
    WinRar = 9,
}

/// 可安全通过 UIA 导航的非标准文件对话框类型。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NonStandardDialogKind {
    #[default]
    None = 0,
    QtFileDialog = 1,
    JetBrainsFileDialog = 2,
}

/// 非标准对话框内可编辑输入框语义角色 (Issue #66)。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NonStandardEditRole {
    #[default]
    None = 0,
    AddressBar = 1,
    FileNameEdit = 2,
}

/// 内嵌搜索选中结果的安全动作决策。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchActionKind {
    #[default]
    NavigateFolderOnly = 0,
    NavigateAndFillFileName = 1,
    NavigateFillAndConfirmOpen = 2,
}

/// 内嵌搜索安全动作结构体。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchActionDecision {
    pub kind: SearchActionKind,
    pub use_parent_directory: bool,
}

/// 对话框子控件结构信号。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DialogStructureSignals {
    pub has_def_view: bool,
    pub has_direct_ui: bool,
    pub has_address_band: bool,
    pub has_file_type_combo_1136: bool,
    pub has_file_name_edit_1152: bool,
    pub has_file_name_combo_1148: bool,
    pub has_any_combo_box: bool,
    pub has_tree_view: bool,
    pub has_ok_button: bool,
    pub has_cancel_button: bool,
    pub has_back_button: bool,
    pub has_apply_button: bool,
    pub has_tab_control: bool,
    pub has_progress_indicator: bool,
    pub has_editable_path_input: bool,
    pub is_custom_extract_path_host: bool,
    pub total_controls: i32,
}

/// 对话框模式判定信号。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DialogModeSignals {
    pub architecture: DialogArchitecture,
    pub has_direct_ui: bool,
    pub has_def_view: bool,
    pub has_file_type_combo_1136: bool,
    pub has_file_name_edit_1152: bool,
    pub file_name_edit_has_initial_text: bool,
    pub ok_button_text: String,
    pub dialog_title: String,
    pub system_open_button_text: String,
    pub system_save_button_text: String,
}

/// 非标准对话框 UIA Edit 候选特征快照。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NonStandardEditCandidate {
    pub index: i32,
    pub name: String,
    pub automation_id: String,
    pub help_text: String,
    pub class_name: String,
    pub current_value: String,
    pub rel_center_x: f32,
    pub rel_center_y: f32,
    pub rel_width: f32,
    pub has_keyboard_focus: bool,
}

impl Default for NonStandardEditCandidate {
    fn default() -> Self {
        Self {
            index: -1,
            name: String::new(),
            automation_id: String::new(),
            help_text: String::new(),
            class_name: String::new(),
            current_value: String::new(),
            rel_center_x: -1.0,
            rel_center_y: -1.0,
            rel_width: -1.0,
            has_keyboard_focus: false,
        }
    }
}

/// 非标准对话框目标输入框决策结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NonStandardEditSelection {
    pub index: i32,
    pub role: NonStandardEditRole,
    pub score: i32,
}

impl Default for NonStandardEditSelection {
    fn default() -> Self {
        Self {
            index: -1,
            role: NonStandardEditRole::None,
            score: -10_000,
        }
    }
}

/// 宿主候选快筛输入信号。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DialogHostCandidateSignals {
    pub class_name: String,
    pub process_name: String,
    pub window_title: String,
    pub is_visible: bool,
    pub is_minimized: bool,
    pub has_owner_or_popup_style: bool,
    pub width_px: i32,
    pub height_px: i32,
    pub dpi_scale: f32,
}

/// 统一文件对话框宿主策略描述符（SSOT）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DialogHostDescriptor {
    pub host_kind: DialogHostKind,
    pub non_standard_kind: NonStandardDialogKind,
    pub inferred_mode: DialogMode,
    pub is_wps_office: bool,
    pub supports_ribbon_overlay: bool,
    pub supports_inline_search: bool,
    pub requires_async_uia_verification: bool,
}

/// 异步 UIA 二次确认输入信号。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NonStandardUiaVerificationSignals {
    pub kind: NonStandardDialogKind,
    pub is_wps_office: bool,
    pub has_button: bool,
    pub has_file_list_or_tree: bool,
    pub has_breadcrumb_address_container: bool,
    pub has_local_path_indicator: bool,
    pub has_cloud_only_indicator: bool,
    pub best_edit: NonStandardEditSelection,
}

/// 丝带浮层最终安全定位结果。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RibbonPlacement {
    pub fits: bool,
    pub x: i32,
    pub y: i32,
    pub max_available_width: i32,
}

/// 过滤非目标 WinEvent（保留 `EVENT_OBJECT_INVOKED`，屏蔽非自对象/子项干扰）。
#[inline]
pub const fn should_process_dialog_win_event(
    event: u32,
    hwnd: usize,
    id_object: i32,
    id_child: i32,
) -> bool {
    if hwnd == 0 {
        return false;
    }
    if event != EVENT_OBJECT_INVOKED && (id_object > 0 || id_child != CHILDID_SELF) {
        return false;
    }
    true
}

/// 无 C-locale 依赖的 Unicode 小写折叠（覆盖 ASCII、Latin-1 与西里尔字母）。
#[inline]
pub const fn fold_unicode_lower_invariant(ch: char) -> char {
    let cp = ch as u32;
    if cp >= b'A' as u32 && cp <= b'Z' as u32 {
        return char::from_u32(cp + 32).unwrap();
    }
    if (cp >= 0x00C0 && cp <= 0x00D6) || (cp >= 0x00D8 && cp <= 0x00DE) {
        return char::from_u32(cp + 0x20).unwrap();
    }
    if cp >= 0x0410 && cp <= 0x042F {
        return char::from_u32(cp + 0x20).unwrap();
    }
    if cp == 0x0401 {
        return '\u{0451}';
    }
    ch
}

/// 对整个字符串执行无 C-locale 依赖的 Unicode 小写折叠。
pub fn fold_lower_str(raw: &str) -> String {
    raw.chars().map(fold_unicode_lower_invariant).collect()
}

/// 大小写不敏感相等（支持拉丁/西里尔折叠）。
pub fn eq_ignore_case_invariant(a: &str, b: &str) -> bool {
    let mut ia = a.chars().map(fold_unicode_lower_invariant);
    let mut ib = b.chars().map(fold_unicode_lower_invariant);
    loop {
        match (ia.next(), ib.next()) {
            (Some(ca), Some(cb)) if ca == cb => continue,
            (None, None) => return true,
            _ => return false,
        }
    }
}

/// 判断进程名是否命中受支持的自定义解压/压缩路径对话框策略（如 WinRAR）。
pub fn is_custom_extract_path_dialog_process(process_name: &str) -> bool {
    let base = process_name
        .rsplit_once(['\\', '/'])
        .map_or(process_name, |(_, f)| f);
    if base.is_empty() {
        return false;
    }
    eq_ignore_case_invariant(base, "winrar.exe")
}

/// 标准化按钮/标题文本：移除 `&` 助记符、括号快捷键（如 `(&O)`/`(S)`）与首尾空白/省略号并折叠小写。
pub fn normalize_dialog_ui_label(raw: &str) -> String {
    let chars: Vec<char> = raw.chars().collect();
    let mut cleaned = String::with_capacity(raw.len());
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '&' {
            i += 1;
            continue;
        }
        if (ch == '(' || ch == '\u{FF08}')
            && i + 2 < chars.len()
            && let Some(rel) = chars[i + 1..]
                .iter()
                .position(|&c| c == ')' || c == '\u{FF09}')
        {
            let close = i + 1 + rel;
            if close - i <= 4 {
                i = close + 1;
                continue;
            }
        }
        cleaned.push(fold_unicode_lower_invariant(ch));
        i += 1;
    }
    cleaned
        .trim_matches(|c: char| c.is_whitespace() || c == '.' || c == '\u{2026}')
        .to_string()
}

/// MECE 文件对话框架构纯函数分类器。
pub fn classify_dialog_architecture(s: &DialogStructureSignals) -> DialogArchitecture {
    if s.is_custom_extract_path_host
        && s.has_tree_view
        && s.has_editable_path_input
        && s.has_ok_button
        && !s.has_back_button
        && !s.has_progress_indicator
    {
        return DialogArchitecture::CustomExtractPathDialog;
    }

    if s.has_back_button || s.has_apply_button || s.has_tab_control || s.has_progress_indicator {
        return DialogArchitecture::Unknown;
    }
    if !s.has_ok_button {
        return DialogArchitecture::Unknown;
    }

    if (s.has_direct_ui || s.has_address_band)
        && (s.has_def_view || (s.has_direct_ui && s.has_address_band))
    {
        return DialogArchitecture::ModernIFileDialog;
    }
    if s.has_def_view {
        return DialogArchitecture::LegacyExplorer;
    }
    if s.has_tree_view
        && s.has_cancel_button
        && s.total_controls <= 18
        && !s.has_file_name_edit_1152
        && !s.has_file_name_combo_1148
    {
        return DialogArchitecture::BrowseForFolder;
    }
    if s.has_file_name_edit_1152 || s.has_file_name_combo_1148 {
        return DialogArchitecture::ClassicOpenFileName;
    }
    DialogArchitecture::Unknown
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    if haystack.is_empty() {
        return false;
    }
    needles
        .iter()
        .any(|&n| !n.is_empty() && haystack.contains(n))
}

/// 文件对话框 3 模式精确分类器（结构指纹 + 系统 MUI + 多语种词表 + 预填保守兜底）。
pub fn classify_dialog_mode(s: &DialogModeSignals) -> DialogMode {
    if s.architecture == DialogArchitecture::Unknown {
        return DialogMode::Unknown;
    }
    if matches!(
        s.architecture,
        DialogArchitecture::BrowseForFolder | DialogArchitecture::CustomExtractPathDialog
    ) {
        return DialogMode::PickFolder;
    }

    let ok_norm = normalize_dialog_ui_label(&s.ok_button_text);
    let title_norm = normalize_dialog_ui_label(&s.dialog_title);
    let sys_open_norm = normalize_dialog_ui_label(&s.system_open_button_text);
    let sys_save_norm = normalize_dialog_ui_label(&s.system_save_button_text);

    const PICK_FOLDER_KEYWORDS: &[&str] = &[
        "选择文件夹",
        "选择目录",
        "選擇資料夾",
        "選擇目錄",
        "select folder",
        "choose folder",
        "pick folder",
        "browse for folder",
        "フォルダーの選択",
        "フォルダの選択",
        "フォルダーを選択",
        "폴더 선택",
        "выбор папки",
        "выбрать папку",
        "selecionar pasta",
        "escolher pasta",
        "seleccionar carpeta",
        "elegir carpeta",
    ];
    if contains_any(&ok_norm, PICK_FOLDER_KEYWORDS) {
        return DialogMode::PickFolder;
    }

    if !sys_save_norm.is_empty() && ok_norm == sys_save_norm {
        return DialogMode::SaveFile;
    }
    if !sys_open_norm.is_empty() && ok_norm == sys_open_norm {
        const SAVE_TITLE_GUARDS: &[&str] = &[
            "另存为",
            "另存新檔",
            "另存新档",
            "save as",
            "名前を付けて保存",
            "다른 이름으로 저장",
            "сохранить как",
            "salvar como",
            "guardar como",
        ];
        if contains_any(&title_norm, SAVE_TITLE_GUARDS) {
            return DialogMode::SaveFile;
        }
        return DialogMode::OpenFile;
    }

    const SAVE_KEYWORDS: &[&str] = &[
        "保存",
        "另存",
        "导出",
        "儲存",
        "匯出",
        "save",
        "export",
        "書き出し",
        "エクスポート",
        "저장",
        "내보내기",
        "сохранить",
        "экспорт",
        "salvar",
        "exportar",
        "guardar",
    ];
    const OPEN_KEYWORDS: &[&str] = &[
        "打开",
        "导入",
        "開啟",
        "匯入",
        "open",
        "import",
        "choose file",
        "select file",
        "開く",
        "インポート",
        "열기",
        "가져오기",
        "открыть",
        "импорт",
        "abrir",
        "importar",
    ];

    if contains_any(&ok_norm, SAVE_KEYWORDS) || contains_any(&title_norm, SAVE_KEYWORDS) {
        return DialogMode::SaveFile;
    }
    if contains_any(&ok_norm, OPEN_KEYWORDS) {
        return DialogMode::OpenFile;
    }
    if contains_any(&title_norm, OPEN_KEYWORDS) {
        if s.file_name_edit_has_initial_text
            && ok_norm != "open"
            && ok_norm != "打开"
            && ok_norm != "開啟"
        {
            return DialogMode::SaveFile;
        }
        return DialogMode::OpenFile;
    }

    if s.architecture == DialogArchitecture::ModernIFileDialog
        && s.has_direct_ui
        && s.has_def_view
        && !s.has_file_type_combo_1136
        && !s.file_name_edit_has_initial_text
    {
        return DialogMode::PickFolder;
    }
    if !s.has_file_type_combo_1136
        && !s.has_file_name_edit_1152
        && contains_any(&title_norm, PICK_FOLDER_KEYWORDS)
    {
        return DialogMode::PickFolder;
    }
    if s.file_name_edit_has_initial_text {
        return DialogMode::SaveFile;
    }
    DialogMode::Unknown
}

/// 内嵌搜索确认跳转安全策略（SaveFile / PickFolder / Unknown 铁壁保护，绝不覆写文件名或误提交）。
#[inline]
pub const fn decide_inline_search_action(
    mode: DialogMode,
    item_is_directory: bool,
    ctrl_pressed: bool,
    shift_pressed: bool,
) -> SearchActionDecision {
    if item_is_directory {
        return SearchActionDecision {
            kind: SearchActionKind::NavigateFolderOnly,
            use_parent_directory: false,
        };
    }
    if ctrl_pressed {
        return SearchActionDecision {
            kind: SearchActionKind::NavigateFolderOnly,
            use_parent_directory: true,
        };
    }
    if matches!(mode, DialogMode::OpenFile) {
        return SearchActionDecision {
            kind: if shift_pressed {
                SearchActionKind::NavigateFillAndConfirmOpen
            } else {
                SearchActionKind::NavigateAndFillFileName
            },
            use_parent_directory: true,
        };
    }
    SearchActionDecision {
        kind: SearchActionKind::NavigateFolderOnly,
        use_parent_directory: true,
    }
}

/// 现代 IFileDialog 零 SendInput 回退护栏：严禁 PickFolder / Unknown / 安装向导触发底部文件名框回退。
#[inline]
pub const fn can_use_modern_filename_box_fallback(
    architecture: DialogArchitecture,
    mode: DialogMode,
    is_installer_or_wizard: bool,
) -> bool {
    if is_installer_or_wizard {
        return false;
    }
    matches!(architecture, DialogArchitecture::ModernIFileDialog)
        && matches!(mode, DialogMode::OpenFile | DialogMode::SaveFile)
}

/// 根据面包屑工具栏左右边界与最右可见项计算可安全点击激活地址栏的客户区 X 坐标。
pub fn compute_breadcrumb_blank_click_x(
    bar_left: i32,
    bar_right: i32,
    max_visible_item_right: i32,
    min_gap_px: i32,
) -> Option<i32> {
    let bar_width = bar_right - bar_left;
    if bar_width < 24 {
        return None;
    }
    let safe_min_gap = min_gap_px.max(2);
    let item_right_clamped = max_visible_item_right.clamp(bar_left, bar_right);
    let trailing_gap = bar_right - item_right_clamped;
    if trailing_gap < safe_min_gap {
        return None;
    }
    let target_screen_x = item_right_clamped + trailing_gap / 2;
    let client_x = target_screen_x - bar_left;
    Some(client_x.clamp(4, bar_width - 4))
}

/// 解析快速跳转候选目录：遇到普通文件时安全降级为其父目录（保留盘符根目录尾斜杠）。
pub fn resolve_quick_jump_directory_candidate(
    raw_path: &str,
    path_is_directory: bool,
    path_is_regular_file: bool,
) -> Option<String> {
    if raw_path.is_empty() {
        return None;
    }
    if path_is_directory {
        return Some(raw_path.to_string());
    }
    if !path_is_regular_file {
        return None;
    }
    let mut normalized = raw_path.to_string();
    while normalized.len() > 3 && (normalized.ends_with('\\') || normalized.ends_with('/')) {
        normalized.pop();
    }
    let sep = normalized.rfind(['\\', '/'])?;
    if sep == 0 {
        return None;
    }
    let bytes = normalized.as_bytes();
    if sep == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Some(normalized[..3].to_string());
    }
    Some(normalized[..sep].to_string())
}

/// 混合多屏 DPI 缩放计算：对 DPI-Unaware 窗口取 `max(window_scale, monitor_scale)` 防止浮层过小。
#[inline]
pub fn compute_effective_dialog_dpi_scale(window_scale: f32, monitor_scale: f32) -> f32 {
    let safe_win = if window_scale.is_finite() {
        window_scale.clamp(MIN_DIALOG_DPI_SCALE, MAX_DIALOG_DPI_SCALE)
    } else {
        1.0
    };
    let safe_mon = if monitor_scale.is_finite() {
        monitor_scale.clamp(MIN_DIALOG_DPI_SCALE, MAX_DIALOG_DPI_SCALE)
    } else {
        1.0
    };
    safe_win.max(safe_mon)
}

#[inline]
pub fn is_bottom_dock_position(pos_config: &str) -> bool {
    matches!(pos_config, "bottom" | "bottom-right" | "bottom-center")
}

#[inline]
pub fn is_center_dock_position(pos_config: &str) -> bool {
    matches!(pos_config, "top-center" | "bottom-center")
}

/// 计算丝带浮层完整安全定位（完整支持多屏负坐标、混合 DPI 与底边贴任务栏自动内收）。
pub fn compute_safe_ribbon_placement(
    frame_rect: ScreenRect,
    monitor_work_area: ScreenRect,
    dpi_scale: f32,
    ribbon_width: i32,
    ribbon_height: i32,
    pos_config: &str,
) -> RibbonPlacement {
    let safe_scale = if dpi_scale.is_finite() && dpi_scale > 0.1 {
        dpi_scale
    } else {
        1.0
    };
    let is_bottom = is_bottom_dock_position(pos_config);
    let left_reserve =
        ((if is_bottom { RIBBON_BOTTOM_SIDE_MARGIN_DP } else { RIBBON_TOP_LEFT_RESERVE_DP })
            * safe_scale) as i32;
    let right_reserve =
        ((if is_bottom { RIBBON_BOTTOM_SIDE_MARGIN_DP } else { RIBBON_TOP_RIGHT_RESERVE_DP })
            * safe_scale) as i32;

    let left_bound = frame_rect.left + left_reserve;
    let right_bound = frame_rect.right - right_reserve;
    let max_available_width = right_bound - left_bound;
    let min_width = (RIBBON_MIN_AVAILABLE_WIDTH_DP * safe_scale) as i32;

    if max_available_width < min_width || ribbon_width <= 0 || ribbon_width > max_available_width {
        return RibbonPlacement {
            fits: false,
            x: left_bound,
            y: frame_rect.top,
            max_available_width,
        };
    }

    let mut pos_x = if is_center_dock_position(pos_config) {
        frame_rect.left + (frame_rect.width() - ribbon_width) / 2
    } else {
        right_bound - ribbon_width
    };
    pos_x = pos_x.min(right_bound - ribbon_width).max(left_bound);

    let pos_y = if is_bottom {
        let gap = (RIBBON_BOTTOM_GAP_DP * safe_scale).round() as i32;
        let mut desired_y = frame_rect.bottom + gap;
        if monitor_work_area.bottom > monitor_work_area.top
            && desired_y + ribbon_height > monitor_work_area.bottom
        {
            desired_y = (frame_rect.bottom - ribbon_height - gap).max(monitor_work_area.top);
        }
        desired_y
    } else {
        frame_rect.top + (RIBBON_TOP_OFFSET_DP * safe_scale).round() as i32
    };

    RibbonPlacement {
        fits: true,
        x: pos_x,
        y: pos_y,
        max_available_width,
    }
}

/// 识别受支持的文件管理器窗口类型（零磁盘 I/O）。
pub fn classify_file_manager_window(class_name: &str, process_name: &str) -> FileManagerKind {
    match class_name {
        "CabinetWClass" | "ExploreWClass" => return FileManagerKind::WindowsExplorer,
        "TTOTAL_CMD" => return FileManagerKind::TotalCommander,
        "dopus.lister" => return FileManagerKind::DirectoryOpus,
        "ArkeWindow" => return FileManagerKind::Arke,
        "ArkeWindow.Popup" => return FileManagerKind::None,
        "WinRarWindow" => return FileManagerKind::WinRar,
        _ => {}
    }

    let proc_base = process_name
        .rsplit_once(['\\', '/'])
        .map_or(process_name, |(_, f)| f);

    if eq_ignore_case_invariant(proc_base, "winrar.exe") && class_name != "#32770" {
        return FileManagerKind::WinRar;
    }
    if eq_ignore_case_invariant(proc_base, "arke.exe") {
        return FileManagerKind::Arke;
    }
    if eq_ignore_case_invariant(proc_base, "onecommander.exe")
        || eq_ignore_case_invariant(proc_base, "onecommanderv3.exe")
    {
        return FileManagerKind::OneCommander;
    }
    if eq_ignore_case_invariant(proc_base, "xyplorer.exe") {
        return FileManagerKind::Xyplorer;
    }
    if eq_ignore_case_invariant(proc_base, "q-dir.exe")
        || eq_ignore_case_invariant(proc_base, "q-dir_x64.exe")
        || eq_ignore_case_invariant(proc_base, "q-dir_x86.exe")
    {
        return FileManagerKind::QDir;
    }
    if eq_ignore_case_invariant(proc_base, "totalcmd.exe")
        || eq_ignore_case_invariant(proc_base, "totalcmd64.exe")
    {
        return FileManagerKind::TotalCommander;
    }
    if eq_ignore_case_invariant(proc_base, "dopus.exe") && class_name.contains("dopus") {
        return FileManagerKind::DirectoryOpus;
    }
    if eq_ignore_case_invariant(proc_base, "rustyfiles.exe") && class_name != "#32770" {
        return FileManagerKind::ModernThirdParty;
    }
    const MODERN_PROCS: &[&str] = &[
        "files.exe",
        "files-dev.exe",
        "doublecmd.exe",
        "freecommander.exe",
        "multicommander.exe",
        "explorer++.exe",
        "fpilot.exe",
    ];
    if MODERN_PROCS
        .iter()
        .any(|p| eq_ignore_case_invariant(proc_base, p))
    {
        return FileManagerKind::ModernThirdParty;
    }
    FileManagerKind::None
}

/// 获取 Windows 毫秒级单调时钟（用于自动切窗三明治状态机与防抖窗口计算）。
#[inline]
pub fn monotonic_tick_ms() -> u64 {
    #[cfg(windows)]
    {
        // SAFETY: GetTickCount64 无指针入参，线程安全且单调递增。
        unsafe { windows::Win32::System::SystemInformation::GetTickCount64() }
    }
    #[cfg(not(windows))]
    {
        0
    }
}

pub use crate::non_standard_policy::*;

// ── Listary 风格切窗自动同步（Auto-Switch）三明治状态机 ──────────────────────

/// 前台窗口角色分类。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ForegroundWindowRole {
    #[default]
    Other,
    TrackedDialog,
    SupportedFileManager,
    OwnOverlay,
}

/// 自动切窗同步裁决。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AutoSwitchDecision {
    pub should_sync: bool,
    pub target_dialog: usize,
    pub source_file_manager: usize,
}

/// 严格三明治序列状态机：`对话框 D -> 受支持文件管理器 M -> 返回对话框 D`。
#[derive(Debug, Default)]
pub struct AutoSwitchStateMachine {
    active_dialog: usize,
    visited_file_manager: usize,
    visited_at_tick_ms: u64,
    ready_to_sync: bool,
    pending_owner_redirect: bool,
    owner_redirect_tick_ms: u64,
}

impl AutoSwitchStateMachine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn on_foreground_changed(
        &mut self,
        hwnd: usize,
        role: ForegroundWindowRole,
        now_tick_ms: u64,
        is_owner_of_active_dialog: bool,
    ) -> AutoSwitchDecision {
        if role == ForegroundWindowRole::OwnOverlay {
            return AutoSwitchDecision::default();
        }
        if role == ForegroundWindowRole::TrackedDialog {
            let owner_grace_expired = self.pending_owner_redirect
                && (now_tick_ms < self.owner_redirect_tick_ms
                    || (now_tick_ms - self.owner_redirect_tick_ms)
                        > AUTO_SWITCH_OWNER_REDIRECT_GRACE_MS);
            self.pending_owner_redirect = false;

            if !owner_grace_expired
                && self.ready_to_sync
                && hwnd != 0
                && hwnd == self.active_dialog
                && self.visited_file_manager != 0
                && now_tick_ms >= self.visited_at_tick_ms
                && (now_tick_ms - self.visited_at_tick_ms) <= AUTO_SWITCH_MAX_WINDOW_MS
            {
                let src_fm = self.visited_file_manager;
                self.ready_to_sync = false;
                self.visited_file_manager = 0;
                self.visited_at_tick_ms = 0;
                return AutoSwitchDecision {
                    should_sync: true,
                    target_dialog: hwnd,
                    source_file_manager: src_fm,
                };
            }

            self.active_dialog = hwnd;
            self.visited_file_manager = 0;
            self.visited_at_tick_ms = 0;
            self.ready_to_sync = false;
            return AutoSwitchDecision::default();
        }

        if role == ForegroundWindowRole::SupportedFileManager {
            self.pending_owner_redirect = false;
            if self.active_dialog != 0 && hwnd != 0 {
                self.visited_file_manager = hwnd;
                self.visited_at_tick_ms = now_tick_ms;
                self.ready_to_sync = true;
            }
            return AutoSwitchDecision::default();
        }

        if is_owner_of_active_dialog
            && self.ready_to_sync
            && self.active_dialog != 0
            && self.visited_file_manager != 0
        {
            self.pending_owner_redirect = true;
            self.owner_redirect_tick_ms = now_tick_ms;
            return AutoSwitchDecision::default();
        }

        self.reset();
        AutoSwitchDecision::default()
    }

    pub fn on_dialog_closed(&mut self, hwnd: usize) {
        if hwnd != 0 && hwnd == self.active_dialog {
            self.reset();
        }
    }

    pub fn reset(&mut self) {
        self.active_dialog = 0;
        self.visited_file_manager = 0;
        self.visited_at_tick_ms = 0;
        self.ready_to_sync = false;
        self.pending_owner_redirect = false;
        self.owner_redirect_tick_ms = 0;
    }

    pub const fn active_dialog(&self) -> usize {
        self.active_dialog
    }

    pub const fn is_ready_to_sync(&self) -> bool {
        self.ready_to_sync
    }
}

// ── 文件列表区直接打字唤起内嵌搜索安全策略 ───────────────────────────────────

/// 直接打字宿主类型。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DirectTypeHostKind {
    #[default]
    None = 0,
    FileDialog = 1,
    WindowsExplorer = 2,
}

/// 直接打字上下文输入。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DirectTypeContextInfo {
    pub host_kind: DirectTypeHostKind,
    pub is_text_input_control: bool,
    pub is_file_list_control: bool,
    pub has_ctrl_or_alt_or_win: bool,
    pub shift_pressed: bool,
    pub is_ime_composing: bool,
    pub is_popup_menu_or_modal_open: bool,
}

/// 判定焦点控件是否严格位于文件列表区（避让所有 Edit / ComboBox / 地址栏 / Win11 XAML 栏）。
pub fn is_focused_control_in_shell_def_view_file_list(
    focused_class: &str,
    ancestor_classes: &[&str],
    has_active_caret: bool,
    in_menu_mode: bool,
) -> bool {
    if has_active_caret || in_menu_mode || focused_class.is_empty() {
        return false;
    }
    const BLOCKED: &[&str] = &[
        "Edit",
        "ComboBox",
        "ComboBoxEx32",
        "SysTreeView32",
        "Button",
        "ToolbarWindow32",
        "SearchEditBoxWrapperClass",
        "AutoSuggestBox",
        "DesktopWindowXamlSource",
        "Windows.UI.Input.InputSite.WindowClass",
        "Microsoft.UI.Content.DesktopChildSiteBridge",
    ];
    if BLOCKED.contains(&focused_class)
        || focused_class.starts_with("RichEdit")
        || focused_class.starts_with("RICHEDIT")
    {
        return false;
    }
    if focused_class == "SHELLDLL_DefView" {
        return true;
    }
    if focused_class != "DirectUIHWND" && focused_class != "SysListView32" {
        return false;
    }
    for &anc in ancestor_classes {
        if matches!(
            anc,
            "UniversalSearchBand"
                | "SearchBox"
                | "Address Band Root"
                | "Breadcrumb Parent"
                | "TravelBand"
                | "ReBarWindow32"
        ) {
            return false;
        }
        if anc == "SHELLDLL_DefView" {
            return true;
        }
    }
    false
}

/// 将直接打字触发虚拟键码转换为起始 ASCII 搜索字符（排除空格保护 QuickLook 与 IME `VK_PROCESSKEY`）。
#[inline]
pub const fn resolve_direct_type_starter_char(
    vk_code: u32,
    shift_down: bool,
    caps_lock_on: bool,
) -> Option<char> {
    const VK_SPACE: u32 = 0x20;
    const VK_PROCESSKEY: u32 = 0xE5;
    if vk_code == VK_SPACE || vk_code == VK_PROCESSKEY {
        return None;
    }
    if vk_code >= b'A' as u32 && vk_code <= b'Z' as u32 {
        let upper = shift_down != caps_lock_on;
        let code = if upper { vk_code } else { vk_code + 32 };
        return Some(code as u8 as char);
    }
    if vk_code >= b'0' as u32 && vk_code <= b'9' as u32 && !shift_down {
        return Some(vk_code as u8 as char);
    }
    None
}

/// 判定本次按键是否允许触发直接打字唤起内嵌搜索。
#[inline]
pub const fn should_trigger_direct_type_search(
    vk_code: u32,
    ctx: &DirectTypeContextInfo,
    direct_type_enabled: bool,
) -> bool {
    if !direct_type_enabled {
        return false;
    }
    if matches!(ctx.host_kind, DirectTypeHostKind::None) {
        return false;
    }
    if ctx.is_text_input_control || !ctx.is_file_list_control {
        return false;
    }
    if ctx.has_ctrl_or_alt_or_win || ctx.is_ime_composing || ctx.is_popup_menu_or_modal_open {
        return false;
    }
    resolve_direct_type_starter_char(vk_code, ctx.shift_pressed, false).is_some()
}
