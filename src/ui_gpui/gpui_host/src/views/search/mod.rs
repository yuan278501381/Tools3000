// ─────────────────────────────────────────────────────────────────────────────
// search/mod.rs — Tools3000 生产级全局秒搜宿主入口、结构体定义与生命周期
//
// 职责切分：
//   - calculator.rs      : 离线零依赖科学计算器与进制/单位换算引擎
//   - folder_scope.rs    : 目录作用域路径规范化、裸粘贴自动提取胶囊与作用域查询合成
//   - model.rs           : 数据模型、Windows FILETIME、高亮工具、11 分类与 30 条语法目录
//   - query_pipeline.rs  : 查询词解析合成、排序导出、异步回包泵与流式/虚拟视口检索管线
//   - actions.rs         : 交互命令、文件操作、排除与过滤变更、键盘快捷键总控
//   - render_overlays.rs : 计算器条、语法手册、历史浮层、空态首页、右键菜单与 Inspector
//   - render.rs          : 主窗口顶栏、工具栏、虚拟表格与底部状态栏 Render 实现
//   - ../search_*.rs     : 虚拟表格、扩展属性、列管理弹窗、浮层抽屉与网页直达排序引擎
// ─────────────────────────────────────────────────────────────────────────────

pub(in self) use std::collections::{HashMap, HashSet, VecDeque};
pub(in self) use std::ops::Range;
pub(in self) use std::path::PathBuf;
pub(in self) use std::sync::atomic::{AtomicU32, Ordering as AtomicOrdering};
pub(in self) use std::sync::{Arc, Mutex};
pub(in self) use std::time::{Duration, Instant};

pub(in self) use gpui_kit::component::button::ButtonVariants;
pub(in self) use gpui_kit::component::input::{InputEvent, InputState};
pub(in self) use gpui_kit::component::scroll::ScrollableElement;
pub(in self) use gpui_kit::component::spinner::Spinner;
pub(in self) use gpui_kit::component::{v_flex, TitleBar};
pub(in self) use gpui_kit::prelude::FluentBuilder;
pub(in self) use gpui_kit::{
    div, hsla, img, px, rgb, AppContext, ClipboardItem, Context, Entity, Focusable, FontWeight,
    HighlightStyle, Image, ImageFormat, ImageSource, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, ParentElement, Render,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, StyledImage, StyledText,
    Subscription, UnderlineStyle, Window,
};
pub(in self) use serde_json::{json, Value};
pub(in self) use tools3000_ipc_client::{call_rpc, call_rpc_fire_and_forget};

#[path = "../search_table.rs"]
mod search_table;
mod recycle;
mod batch;
#[path = "../search_properties.rs"]
mod search_properties;
#[path = "../search_column_modals.rs"]
mod search_column_modals;
#[path = "../search_overlays.rs"]
mod search_overlays;
#[allow(dead_code)]
#[path = "../search_web_rank.rs"]
mod search_web_rank;

mod actions;
mod calculator;
mod file_exclusions;
mod folder_scope;
mod model;
mod pinned_categories;
mod pinned_items;
mod pinned_launch_guard;
mod prefs_tabs;
mod query_guards;
mod query_pipeline;
mod render;
mod render_overlays;
mod viewport_store;

pub use calculator::{eval_quick_calculator, CalcKind, CalcResult};
pub use folder_scope::{extract_leading_existing_dir_scope, normalize_folder_scope_path};
pub use model::{
    decode_icon_data_uri, extract_highlight_keywords, format_windows_filetime_local,
    ContentSnippet, DbStatsInfo, DriveInfo, PinnedLaunchItem, PinnedSearchItem, SearchHit,
    SearchHistoryItem, SearchUserSettings,
};
pub(in self) use file_exclusions::{
    encode_file_exclusion_for_service, resolve_hit_file_exclusion_rule,
};
pub(in self) use pinned_categories::{
    derive_pinned_title_from_target, parse_keywords_input, PinnedCategoryContextMenuState,
    PinnedCategoryDrag, PinnedCategoryModalState,
};
pub(in self) use pinned_items::{
    infer_pinned_item_kind, normalize_home_section_order, HomeSectionDrag, PinnedItemCardDrag,
    PinnedItemContextMenuState, PinnedItemEditorModalState, DEFAULT_HOME_SECTIONS,
};
pub(in self) use pinned_launch_guard::try_acquire_pinned_launch_guard;
pub use query_guards::{query_requests_path_match, should_dismiss_on_escape};

#[cfg(test)]
use model::{compute_highlight_ranges, format_windows_filetime_utc};
#[cfg(test)]
use query_pipeline::{
    canonical_backend_search_mode, compose_backend_query, resolve_search_debounce_ms,
    should_dispatch_explicit_cancel_before_query, sort_progressive_content_hits,
    tokenize_search_query,
};

pub(in self) use calculator::{
    has_category_or_type_prefix, has_search_scope_prefix, normalize_fullwidth_colon,
};
pub(in self) use folder_scope::{apply_folder_scope_to_query, folder_scope_display_label};
pub(in self) use model::{
    add_custom_content_formats, apply_remote_settings_to_struct, can_run_as_admin_hit,
    compose_viewport_open_payload, current_local_timestamp_compact, format_relative_dir_in_scope,
    format_size, format_thousands_u64, is_initializing_error_text, is_pinnable_image_name,
    localize_index_phase, parse_u64_field, remove_custom_content_format_entry,
    render_highlighted_text, render_snippet_highlighted_text, toggle_drive_selection,
    rename_stem_end, rename_without_overwrite, visual_category_for_ext, visual_for_category, CategorySpec, RemoteSearchSyncSnapshot,
    SyntaxGuideItem, HOME_QUICK_EXAMPLES, PRIMARY_CATEGORY_VISIBLE_LIMIT, SEARCH_CATEGORIES,
    SYNTAX_GUIDE_ITEMS, SYNTAX_TABS,
};
pub(in self) use query_pipeline::{
    apply_local_window_topmost, build_results_csv_utf8_bom, detect_explicit_category_from_query,
    extract_sort_directive_from_query, is_effective_content_search, is_honest_empty_index_state,
    is_local_only_prefix_query, matches_preview_shortcut, normalize_category_order,
    notify_search_window_shown_only, parse_hit_from_json, parse_pinned_searches_from_value,
    request_search_service_warmup, should_defer_initial_empty_search,
    should_warmup_service_on_window_show, is_service_standby_state,
    should_show_prefs_first_run_hint,
    sort_hits, strip_leading_category_prefix, tokenize_quote_aware,
    LiveWatchRefreshGuard, SettingsFetchSingleflight,
};

pub(in self) use search_column_modals::{ColumnManagerModalState, PropertyPickerModalState};
pub(in self) use search_overlays::{
    apply_syntax_completion_to_query, compute_syntax_completions, localized_category_label,
    CategoryContextMenu, CategoryReorderDrag, ContentScanPausedState, PinnedEditorModalState,
    SyntaxCompletionItem, SyntaxCompletionState, EXCLUDED_PATHS_MAX_ITEMS,
};
pub(in self) use search_properties::{
    PropertyCellValue, ViewportPropertyCache, PROPERTY_BATCH_MAX_FILES,
};
pub(in self) use search_table::{
    canonical_sort_field, compute_resolved_column_widths, default_sort_direction_for_field,
    is_server_sortable_field, resolve_any_column_text, sort_hits_by_field, table_row_stride,
    ColumnMenuState, ColumnReorderDrag, ColumnResizeDrag, HScrollDrag, SearchColumnsConfig,
    TableColId, VScrollDrag, ViewportPageInsertOutcome, VirtualViewportStore, SCROLLBAR_GUTTER_W,
    TABLE_BODY_PAD_Y, VIEWPORT_PAGE_SIZE,
};
pub(in self) use search_web_rank::{
    default_result_type_order, detect_web_engine_trigger, engine_brand_hex,
    is_web_prioritized_before_files, normalize_disabled_result_types, normalize_result_type_order,
    WebEngineEditorState, WebSearchConfig, WebSearchEngine,
};

pub(in self) use crate::assets_icons::lucide_svg;
pub(in self) use crate::host_router::is_ipc_connected;
pub(in self) use crate::i18n::{
    self, h_dir, icon_chevron_forward, is_rtl, ltr_isolate, RtlStyledExt,
};
pub(in self) use crate::ipc_errors::friendly_backend_error;
pub(in self) use crate::theme_bridge::{
    apply_appearance_ui_scale_update, apply_gpui_theme, format_ui_scale_toast_label, hex_alpha,
    sync_window_rem_size, GpuiPalette,
};
pub(in self) use crate::typography::{
    current_ui_scale_factor, fpx, parse_ui_scale_shortcut_delta, scale_dim, spx, TYPE_BODY,
    TYPE_CAPTION, TYPE_DISPLAY, TYPE_TITLE,
};
pub(in self) use crate::ui_primitives::{
    clear_search_capsule, desktop_status_bar, flat_divider, floating_shadows, kbd_cap_compact,
    kbd_combo_compact, menu_shortcut_hint, svg_squircle, t3k_btn_icon, t3k_button, t3k_input,
    t3k_input_bare, t3k_textarea, titlebar_clickable, titlebar_safe_content_row,
    tools3000_brand_logo, BTN_H_COMPACT, BTN_H_STANDARD, R_CARD, R_CHIP, R_CONTROL, R_OVERLAY,
    TITLEBAR_H,
};
pub(in self) use crate::window_shell::{
    find_own_window_by_title, hide_own_window_by_title, is_foreground_exempt_from_search_blur,
    is_own_window_visible, save_search_window_placement, sync_ui_scale_for_window_title,
    toggle_own_window_maximized,
};

const SEARCH_WINDOW_TITLE: &str = "Tools3000 搜索";
const COLD_START_RETRY_INTERVAL_MS: u64 = 450;
const COLD_START_RETRY_MAX_SECS: u64 = 25;
const SEARCH_HISTORY_MAX_ITEMS: usize = 25;
const SEARCH_HISTORY_AUTO_RECORD_DELAY_MS: u64 = 1300;
const LIVE_WATCH_INTERVAL_MS: u64 = 3000;
const ICON_CACHE_MAX_ENTRIES: usize = 512;
const SEARCH_HIDE_WARM_TRIM_SECS: u64 = 30;
const SEARCH_WARM_KEEP_RESULTS: usize = 24;
const SEARCH_WARM_KEEP_ICONS: usize = 64;
const ICON_BATCH_MAX_ITEMS: usize = 40;
const DEFAULT_UNLIMITED_QUERY_LIMIT: u64 = 10_000;
const DEFAULT_CONTENT_QUERY_LIMIT: u64 = 500;
const MAX_SNIPPETS_PER_HIT: usize = 5;
const FILETIME_UNIX_EPOCH_TICKS: u64 = 116_444_736_000_000_000;
const FILETIME_TICKS_PER_SEC: u64 = 10_000_000;


// ─────────────────────────────────────────────────────────────────────────────
// 异步回包通道、上下文菜单与行内重命名状态模型
// ─────────────────────────────────────────────────────────────────────────────

enum AsyncUiUpdate {
    SettingsLoaded {
        payload: Value,
        is_initial: bool,
    },
    PinnedLoaded(bool),
    DbStatsLoaded(Value),
    HistoryLoaded(Vec<SearchHistoryItem>),
    DrivesLoaded(Vec<DriveInfo>),
    LocalInstantResults {
        seq: u64,
        hits: Vec<SearchHit>,
        elapsed_ms: u64,
    },
    QueryResults {
        seq: u64,
        hits: Vec<SearchHit>,
        elapsed_ms: u64,
        total_indexed: u64,
        initializing: bool,
        busy: bool,
        error: Option<String>,
        has_more: bool,
        next_cursor: u64,
        plan_id: u64,
        total_candidates: u64,
        progressive_slice: bool,
        silent: bool,
    },
    ViewportOpened {
        seq: u64,
        session_id: u64,
        session_mode: String,
        total_matched: usize,
        total_indexed: u64,
        pinned_hits: Vec<SearchHit>,
        first_page: Vec<SearchHit>,
        elapsed_ms: u64,
        initializing: bool,
        busy: bool,
        error: Option<String>,
        silent: bool,
    },
    ViewportPageLoaded {
        seq: u64,
        session_id: u64,
        page_idx: usize,
        total_matched: usize,
        items: Vec<SearchHit>,
        stale: bool,
    },
    QueryCancelled {
        seq: u64,
    },
    IconsLoaded(Vec<(String, Option<Arc<Image>>)>),
    IndexGeneration {
        running: bool,
        ready: bool,
        generation: u64,
        total_indexed: u64,
    },
    BatchFinished(batch::Outcome),
    RecycleFinished(usize, Result<Option<Vec<String>>, ()>),
    RenameFinished {
        old_path: String,
        ok: bool,
        new_path: Option<String>,
        new_name: String,
        error: Option<String>,
    },
    PropertiesBatchLoaded {
        gen: u64,
        paths: Vec<String>,
        props: Vec<String>,
        values: HashMap<String, HashMap<String, PropertyCellValue>>,
    },
    PinnedBrowseFolderPicked(String),
    LocalLaunchTargetPicked {
        path: String,
        relocate_item_id: Option<String>,
    },
    ScopeBrowseFolderPicked(String),
    ExcludeBrowseFolderPicked(String),
    ActionNotice(String),
    OpenHitFinished {
        name: String,
        reveal: bool,
        ok: bool,
        not_found: bool,
    },
    MicroGuidesLoaded(crate::views::micro_guide::MicroGuideStore),
}

#[derive(Debug, Clone)]
struct ContextMenuState {
    x: f32,
    y: f32,
    hit: SearchHit,
}

#[derive(Debug, Clone)]
struct InlineRename {
    hit: SearchHit,
    row: usize,
    saving: bool,
}

#[derive(Debug, Clone)]
struct ProgressiveScanState {
    seq: u64,
    backend_query: String,
    mode: &'static str,
    cursor: u64,
    plan_id: u64,
    total_candidates: u64,
    accumulated_ms: u64,
    target_limit: usize,
    seen_paths: HashSet<String>,
}

pub struct SearchAppView {
    dark: bool,
    accent: String,
    surface_material: crate::theme_bridge::SurfaceMaterial,
    query: String,
    folder_scope: Option<String>,
    pending_scope_from_picker: Option<String>,
    pending_hide_after_open: bool,
    folder_picker_open: bool,
    search_mode: &'static str, // "name" | "content" | "both"
    category: &'static str,
    content_sub_scope: Option<&'static str>, // Some("doc") | Some("code")
    pinned: bool,
    window_visible: bool,
    shown_at: Instant,
    hidden_at: Option<Instant>,
    warm_trimmed_after_hide: bool,
    placement_ready: bool,
    placement_save_epoch: u64,
    inspector_open: bool,

    // 浮层与抽屉状态（Esc 按栈逐层关闭）
    active_web_engine_id: Option<String>,
    web_quick_picker_open: bool,
    web_engine_editor: Option<WebEngineEditorState>,
    syntax_help_open: bool,
    syntax_tab: &'static str,
    prefs_drawer_open: bool,
    prefs_active_tab: &'static str,
    prefs_expanded_format_cats: HashSet<&'static str>,
    prefs_layout_section_expanded: bool,
    cat_more_menu_open: bool,
    status_menu_open: bool,
    syntax_completion_idx: usize,
    syntax_completion_dismissed_query: String,
    history_dropdown_open: bool,
    history_active_idx: usize,
    pinned_popover_open: bool,
    pinned_editor_modal: Option<PinnedEditorModalState>,
    pinned_item_editor_modal: Option<PinnedItemEditorModalState>,
    pinned_item_ctx_menu: Option<PinnedItemContextMenuState>,
    pending_pitem_target_from_picker: Option<String>,
    home_section_drag: Option<HomeSectionDrag>,
    pinned_item_card_drag: Option<PinnedItemCardDrag>,
    last_pinned_launch_guard: Option<(String, Instant)>,
    active_pinned_category_id: String,
    pinned_category_drag: Option<PinnedCategoryDrag>,
    pinned_category_ctx_menu: Option<PinnedCategoryContextMenuState>,
    pinned_category_modal: Option<PinnedCategoryModalState>,
    context_menu: Option<ContextMenuState>,
    context_menu_active_idx: usize,
    inline_rename: Option<InlineRename>,
    restore_query_focus: bool,
    results_focus: gpui_kit::FocusHandle,
    recycling: bool,
    selection: batch::Selection,
    batch: Option<batch::Batch>,
    batch_input: Entity<gpui_kit::component::input::TextareaState>,
    column_manager_modal: Option<ColumnManagerModalState>,
    property_picker_modal: Option<PropertyPickerModalState>,

    // Everything + Spotlight 旗舰级多列表格与物理双轴独立滚动引擎状态
    columns_config: SearchColumnsConfig,
    column_menu: Option<ColumnMenuState>,
    column_resize_drag: Option<ColumnResizeDrag>,
    column_reorder_drag: Option<ColumnReorderDrag>,
    last_resolved_widths: HashMap<TableColId, f32>,
    viewport: VirtualViewportStore,
    vscroll_row_pos: f64,
    var_vscroll_px: f64,
    last_var_prefix_tops: Vec<f64>,
    vscroll_drag: Option<VScrollDrag>,
    hscroll_px: f32,
    hscroll_drag: Option<HScrollDrag>,
    table_body_hovered: bool,
    vscroll_gutter_hovered: bool,
    hscroll_gutter_hovered: bool,
    measured_table_h: Arc<AtomicU32>,
    measured_table_x: Arc<AtomicU32>,
    measured_table_y: Arc<AtomicU32>,
    measured_vtrack_y: Arc<AtomicU32>,
    measured_vtrack_h: Arc<AtomicU32>,
    measured_htrack_x: Arc<AtomicU32>,
    measured_htrack_w: Arc<AtomicU32>,
    last_available_table_w: f32,
    last_max_hscroll_px: f32,
    estimated_table_h: f32,
    viewport_page_throttle_pending: bool,
    last_drag_page_fetch: Option<Instant>,

    // 分类栏单行受控横滚与拖拽重排状态
    cat_scroll_x: f32,
    cat_reorder_drag: Option<CategoryReorderDrag>,
    result_order_drag: Option<search_web_rank::ResultOrderDrag>,
    cat_context_menu: Option<CategoryContextMenu>,
    measured_cat_x: Arc<AtomicU32>,
    measured_cat_y: Arc<AtomicU32>,

    // 48+ Windows Shell 扩展属性缓存
    prop_cache: ViewportPropertyCache,

    // 结果与运行状态（默认无选中行 None，符合搜索热键二段切换/预览规范）
    selected_idx: Option<usize>,
    elapsed_ms: u64,
    total_indexed: u64,
    searching: bool,
    service_initializing: bool,
    rebuilding_index: bool,
    query_seq: u64,
    debounce_seq: u64,
    cancel_heal_budget_seq: u64,
    history_record_seq: u64,
    main_query_arrived_for_seq: u64,
    progressive_scan: Option<ProgressiveScanState>,
    content_scan_paused: Option<ContentScanPausedState>,
    scan_progress: Option<(u64, u64)>, // (scanned, total)
    last_excluded_undo_path: Option<String>,
    last_excluded_undo_file_pattern: Option<String>,

    // 提示与计算器反馈
    error_banner: Option<String>,
    action_notice: Option<String>,
    calc_result: Option<CalcResult>,
    calc_copied_until: Option<Instant>,
    calc_copied_label: Option<String>,

    // 数据集合
    results: Vec<SearchHit>,
    highlight_keywords: Vec<String>,
    region: tools3000_settings_model::region::RegionProfile,
    settings: SearchUserSettings,
    initial_settings_loaded: bool,
    local_empty_query_override: Option<(bool, Instant)>,
    settings_fetch_singleflight: SettingsFetchSingleflight,
    db_stats: DbStatsInfo,
    db_stats_loaded: bool,
    db_stats_fetch_in_flight: bool,
    search_history: Vec<SearchHistoryItem>,
    drives: Vec<DriveInfo>,
    last_recorded_query: String,
    last_index_generation: Option<u64>,
    last_live_refresh_at: Instant,
    live_watch_guard: LiveWatchRefreshGuard,

    // 原生 Shell 图标缓存（按 LRU 顺序淘汰，避免 0ms 暴清或随机驱逐）
    icon_cache: HashMap<String, Option<Arc<Image>>>,
    icon_cache_lru: VecDeque<String>,
    icon_in_flight: HashSet<String>,

    // 上下文微引导状态（与 C++ MicroGuideState.h 共享 /onboarding/microGuides）
    micro_guides: crate::views::micro_guide::MicroGuideStore,
    search_home_guide_visible: bool,
    search_home_guide_counted: bool,

    // 异步回包队列
    async_queue: Arc<Mutex<VecDeque<AsyncUiUpdate>>>,
    pump_active: bool,

    // UI 控件实体与句柄
    query_input: Entity<InputState>,
    rename_input: Entity<InputState>,
    prop_search_input: Entity<InputState>,
    pin_name_input: Entity<InputState>,
    pin_query_input: Entity<InputState>,
    pin_folder_input: Entity<InputState>,
    pitem_title_input: Entity<InputState>,
    pitem_target_input: Entity<InputState>,
    pitem_keywords_input: Entity<InputState>,
    pitem_args_input: Entity<InputState>,
    pcat_name_input: Entity<InputState>,
    custom_fmt_input: Entity<InputState>,
    bm_folder_exclude_input: Entity<InputState>,
    excl_folder_input: Entity<InputState>,
    excl_file_pattern_input: Entity<InputState>,
    web_eng_name_input: Entity<InputState>,
    web_eng_kw_input: Entity<InputState>,
    web_eng_url_input: Entity<InputState>,
    list_scroll_handle: ScrollHandle,
    prefs_scroll_handle: ScrollHandle,
    last_locale_code: String,
    on_hidden_callback: Option<Arc<dyn Fn() + Send + Sync>>,
    _subscriptions: Vec<Subscription>,
}


impl SearchAppView {
    pub fn new(
        initial_query: Option<String>,
        folder_scope: Option<String>,
        dark: bool,
        accent: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let init_q = initial_query.unwrap_or_default();
        let init_scope = folder_scope
            .as_deref()
            .and_then(normalize_folder_scope_path);

        let query_input = cx.new(|cx| {
            let (hint_zh, hint_en) = SEARCH_CATEGORIES[0].placeholder_hint;
            let mut st = InputState::new(window, cx).placeholder(
                i18n::t_or_str("", hint_zh, hint_en),
            );
            if !init_q.is_empty() {
                st = st.default_value(init_q.clone());
            }
            st
        });

        let batch_input = cx.new(|cx| gpui_kit::component::input::TextareaState::new(window, cx)
            .soft_wrap(false));
        let rename_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(i18n::tr_zh_str("输入新名称…")));
        let prop_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::tr_zh_str(
                "过滤 48+ 扩展属性或输入任意 System.* 规范名（如 System.Author）…",
            ))
        });
        let pin_name_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::t_or_str(
                "search.pinnedNamePlaceholder",
                "例如：项目设计稿 / 最近日志…",
                "e.g. Monthly reports, Project docs...",
            ))
        });
        let pin_query_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::t_or_str(
                "search.pinnedQueryPlaceholder",
                "例如：*.psd 或 content:合同（可留空）",
                "e.g. *.psd or content:contract (optional)",
            ))
        });
        let pin_folder_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::t_or_str(
                "search.pinnedFolderPlaceholder",
                "例如：D:\\Work（可留空全盘）",
                "e.g. D:\\Work (leave blank for all drives)",
            ))
        });
        let custom_fmt_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::t_or_str(
                "search.formatInputPlaceholder",
                "逗号或空格批量添加后缀，如 ps1, ch, log2…",
                "Comma or space separated extensions, e.g. ps1, ch, log2...",
            ))
        });
        let bm_folder_exclude_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::tr_zh_str(
                "输入书签文件夹名，如 书签栏/工作 或 Edge:临时",
            ))
        });
        let excl_folder_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::tr_zh_str(
                "输入或粘贴目录路径后按回车添加排除，如 D:\\Temp",
            ))
        });
        let excl_file_pattern_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::tr_zh_str(
                "输入扩展名或文件名模式后回车，如 tmp / *.bak / ~$*",
            ))
        });
        let web_eng_name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(i18n::tr_zh_str("例如：NPM / DeepSeek / 内网 Wiki"))
        });
        let web_eng_kw_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(i18n::tr_zh_str("如 npm / ds")));
        let web_eng_url_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("https://example.com/search?q={query}")
        });
        let pitem_title_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(i18n::tr_zh_str("例如：EditPlus / 常用项目目录"))
        });
        let pitem_target_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(i18n::tr_zh_str("选择或输入 .exe / .lnk / 文件 / 文件夹路径"))
        });
        let pitem_keywords_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(i18n::tr_zh_str("例如：edit, ep（精确输入时置顶直达）"))
        });
        let pitem_args_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::tr_zh_str("可选，例如 --incognito"))
        });
        let pcat_name_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::tr_zh_str("例如：开发工具 / 常用办公"))
        });

        let async_queue = Arc::new(Mutex::new(VecDeque::new()));
        let mut subs = Vec::new();
        let search_win_handle = window.window_handle();
        let weak_self = cx.entity().downgrade();

        // 1. 全量键盘快捷键拦截管线（精确优先级，绝不干扰输入法或选区复制）
        subs.push(cx.intercept_keystrokes(move |ev, window, cx| {
            if window.window_handle() != search_win_handle {
                return;
            }
            let key = ev.keystroke.key.as_str();
            let mods = ev.keystroke.modifiers;
            let Some(ent) = weak_self.upgrade() else {
                return;
            };
            let mut handled = false;
            ent.update(cx, |view, cx| {
                handled = view.handle_intercepted_keystroke(
                    key,
                    mods.control,
                    mods.alt,
                    mods.shift,
                    mods.platform,
                    window,
                    cx,
                );
            });
            if handled {
                cx.stop_propagation();
            }
        }));

        // 2. 窗口拖拽/缩放实时记忆（220ms 防抖异步落盘，0 掉帧且绝不漏记任何拖拽与尺寸修改）
        subs.push(cx.observe_window_bounds(window, |this, window, cx| {
            let color_changed =
                crate::window_shell::sync_color_profile_for_window_title(SEARCH_WINDOW_TITLE);
            let scale_changed = sync_ui_scale_for_window_title(SEARCH_WINDOW_TITLE);
            if color_changed || scale_changed {
                apply_gpui_theme(this.dark, &this.accent, Some(window), cx);
                cx.notify();
            }
            if !this.window_visible || !this.placement_ready {
                return;
            }
            this.placement_save_epoch = this.placement_save_epoch.wrapping_add(1);
            let epoch = this.placement_save_epoch;
            cx.spawn(async move |weak, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(220))
                    .await;
                let should_save = weak
                    .read_with(cx, |this, _| {
                        this.window_visible
                            && this.placement_ready
                            && this.placement_save_epoch == epoch
                    })
                    .unwrap_or(false);
                if should_save {
                    save_search_window_placement(SEARCH_WINDOW_TITLE);
                }
            })
            .detach();
        }));

        // 2b. 拦截标题栏 × / Alt+F4 关闭：先持久化最新位置尺寸再温和隐藏（热复用 0ms 秒开 + 100% 保留坐标）
        let weak_close = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            if let Some(ent) = weak_close.upgrade() {
                ent.update(cx, |this, cx| {
                    this.dismiss_search_window(window, cx);
                });
                return false;
            }
            true
        });

        // 2b+. 管理员提权 UIPI 穿透文件拖放桥（WM_DROPFILES）：
        //      确保即使 Tools3000 以管理员身份运行，从普通权限桌面/资源管理器拖入 .exe / .lnk / 文件夹
        //      也能 100% 穿透 Windows UIPI 拦截直接固定到常用启动区或自动填入添加弹窗。
        {
            let (drop_tx, drop_rx) = std::sync::mpsc::channel::<Vec<std::path::PathBuf>>();
            let drop_rx = std::sync::Arc::new(std::sync::Mutex::new(drop_rx));
            let tx_bridge = drop_tx.clone();
            cx.spawn(async move |weak, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(180))
                    .await;
                let installed = crate::window_shell::install_elevated_uipi_drop_bridge(
                    SEARCH_WINDOW_TITLE,
                    move |paths| {
                        let _ = tx_bridge.send(paths);
                    },
                );
                if !installed {
                    return;
                }
                loop {
                    let rx_clone = drop_rx.clone();
                    let next = cx
                        .background_executor()
                        .spawn(async move {
                            rx_clone.lock().ok().and_then(|g| g.recv().ok())
                        })
                        .await;
                    let Some(paths) = next else {
                        break;
                    };
                    let ok = weak
                        .update(cx, |this, cx| {
                            if this.pinned_item_editor_modal.is_some() {
                                // 弹窗打开态仍可直接消费外部拖入文件并关闭弹窗，避免管理员态丢拖放
                                this.pinned_item_editor_modal = None;
                            }
                            this.ingest_dropped_pinned_paths(&paths, cx);
                        })
                        .is_ok();
                    if !ok {
                        break;
                    }
                }
            })
            .detach();
            let _ = drop_tx;
        }

        // 2c. 失焦自动隐藏（遵守 hideOnBlur && !pinned，且放行 450ms 冷启/热呼聚焦过渡期防止误杀刚呼出的窗口）
        let weak_blur = cx.entity().downgrade();
        subs.push(cx.observe_window_activation(window, move |this, window, cx| {
            if window.is_window_active() {
                this.window_visible = true;
                return;
            }
            // 仅在位置已恢复落定且窗口仍可见时保存，严防冷启/隐藏过渡期覆写用户记忆坐标
            if this.window_visible && this.placement_ready {
                save_search_window_placement(SEARCH_WINDOW_TITLE);
            }
            // 防卡死安全闸：窗口失焦（Alt+Tab / UAC / 系统弹窗打断 WM_CAPTURECHANGED）时
            // 必须无条件释放一切进行中的鼠标拖拽遮罩，防止切回搜索窗后界面被透明 scrim 永久锁死！
            let had_active_drag = this.vscroll_drag.is_some()
                || this.hscroll_drag.is_some()
                || this.column_resize_drag.is_some()
                || this.column_reorder_drag.is_some()
                || this.cat_reorder_drag.is_some()
                || this.result_order_drag.is_some()
                || this.home_section_drag.is_some()
                || this.pinned_item_card_drag.is_some()
                || this.pinned_category_drag.is_some()
                || this.pinned_category_ctx_menu.is_some()
                || this.pinned_category_modal.is_some();
            if had_active_drag {
                this.vscroll_drag = None;
                this.hscroll_drag = None;
                this.column_resize_drag = None;
                this.column_reorder_drag = None;
                this.cat_reorder_drag = None;
                this.result_order_drag = None;
                this.home_section_drag = None;
                this.pinned_item_card_drag = None;
                this.pinned_category_drag = None;
                this.pinned_category_ctx_menu = None;
                this.pinned_category_modal = None;
                this.viewport_page_throttle_pending = false;
                cx.notify();
            }
            if this.window_visible
                && this.shown_at.elapsed() >= Duration::from_millis(450)
                && this.settings.hide_on_blur
                && !this.pinned
                && !had_active_drag
                && this.batch.is_none()
                && !this.recycling
                && this.inline_rename.is_none()
                && this.context_menu.is_none()
                && this.column_menu.is_none()
                && this.cat_context_menu.is_none()
                && this.column_manager_modal.is_none()
                && this.property_picker_modal.is_none()
                && this.pinned_editor_modal.is_none()
                && !this.pinned_popover_open
                && !this.prefs_drawer_open
                && !this.cat_more_menu_open
                && !this.status_menu_open
                && !this.folder_picker_open
                && !is_foreground_exempt_from_search_blur()
            {
                let _ = weak_blur.upgrade();
                this.dismiss_search_window(window, cx);
            }
        }));

        // 3. 搜索输入框变更与回车监听
        subs.push(cx.subscribe_in(
            &query_input,
            window,
            |this, state, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => {
                    let next = state.read(cx).value().to_string();
                    if next != this.query {
                        // 空框直接键入 `?` / `？` 时，立即丝滑呼出语法速查浮层并保持搜索框干净
                        if this.query.is_empty()
                            && (next == "?" || next == "？")
                            && this.active_web_engine_id.is_none()
                            && this.folder_scope.is_none()
                        {
                            this.syntax_help_open = true;
                            this.prefs_drawer_open = false;
                            this.history_dropdown_open = false;
                            this.pinned_popover_open = false;
                            this.cat_more_menu_open = false;
                            this.status_menu_open = false;
                            state.update(cx, |st, cx| {
                                st.set_value(String::new(), window, cx);
                            });
                            cx.notify();
                            return;
                        }
                        // 网页搜索引擎前缀触发（如 `bi ` / `g ` / `bd 关键词` / `gh:gpui`）
                        if this.active_web_engine_id.is_none()
                            && this.category == "all"
                            && this.folder_scope.is_none()
                        {
                            if let Some((eng, rest)) =
                                detect_web_engine_trigger(&next, &this.settings.web_search)
                            {
                                let eid = eng.id.clone();
                                this.active_web_engine_id = Some(eid);
                                this.query = rest.clone();
                                this.selected_idx = None;
                                this.history_dropdown_open = false;
                                this.pinned_popover_open = false;
                                this.web_quick_picker_open = false;
                                state.update(cx, |st, cx| {
                                    st.set_value(rest, window, cx);
                                });
                                this.trigger_search(cx);
                                return;
                            }
                        }
                        // 裸粘贴/输入本地真实文件夹路径 + 空格 -> 自动转为目录作用域胶囊
                        if this.active_web_engine_id.is_none() && this.folder_scope.is_none() {
                            if let Some((dir, remaining)) =
                                extract_leading_existing_dir_scope(&next)
                            {
                                let dir_lbl = folder_scope_display_label(&dir);
                                this.folder_scope = Some(dir);
                                if this.category == "app"
                                    || this.category == "bookmark"
                                    || this.category == "system"
                                {
                                    this.category = "all";
                                }
                                this.query = remaining.clone();
                                this.selected_idx = None;
                                this.syntax_completion_idx = 0;
                                this.syntax_completion_dismissed_query.clear();
                                this.history_dropdown_open = false;
                                this.pinned_popover_open = false;
                                this.web_quick_picker_open = false;
                                this.context_menu = None;
                                this.column_menu = None;
                                this.cat_context_menu = None;
                                state.update(cx, |st, cx| {
                                    st.set_value(remaining, window, cx);
                                });
                                this.sync_input_placeholder(window, cx);
                                this.trigger_search(cx);
                                this.action_notice = Some(i18n::tr_zh_fmt_str(
                                    "已限定在「{{dir}}」内搜索",
                                    &[("dir", dir_lbl.as_str())],
                                ));
                                cx.notify();
                                return;
                            }
                        }
                        this.query = next;
                        this.selected_idx = None;
                        this.syntax_completion_idx = 0;
                        this.syntax_completion_dismissed_query.clear();
                        this.history_dropdown_open = false;
                        this.pinned_popover_open = false;
                        this.web_quick_picker_open = false;
                        this.context_menu = None;
                        this.column_menu = None;
                        this.cat_context_menu = None;
                        // 双向分类前缀联动：手动输入 `cmd:`/`content:`/`pic:`/`doc:` 等显式前缀时自动同步对应分类胶囊
                        if this.active_web_engine_id.is_none() {
                            if let Some(detected_cat) = detect_explicit_category_from_query(&this.query) {
                                if detected_cat != "all" && this.category != detected_cat {
                                    this.category = detected_cat;
                                }
                            }
                        }
                        // 实时解析 `sort:<col>` 排序指令令牌
                        if let Some((sf, sd)) = extract_sort_directive_from_query(&this.query) {
                            if this.settings.sort_field != sf || this.settings.sort_direction != sd {
                                this.settings.sort_field = sf;
                                this.settings.sort_direction = sd;
                            }
                        }
                        this.schedule_debounced_search(cx);
                        this.schedule_auto_record_history(cx);
                    }
                }
                InputEvent::PressEnter { .. } => {
                    this.handle_enter_primary(false, window, cx);
                }
                _ => {}
            },
        ));

        subs.push(cx.subscribe_in(&batch_input, window, |_, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) { cx.notify(); }
        }));

        // 4. 重命名输入框回车确认
        subs.push(cx.subscribe_in(
            &rename_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                match ev {
                    InputEvent::PressEnter { .. } if !this.rename_input.read(cx).is_composing() => {
                        this.confirm_rename(window, cx);
                    }
                    InputEvent::Blur if this.inline_rename.as_ref().is_some_and(|edit| !edit.saving) => {
                        this.inline_rename = None;
                        cx.notify();
                    }
                    _ => {}
                }
            },
        ));

        // 5. 扩展属性选择器过滤输入监听
        subs.push(cx.subscribe_in(
            &prop_search_input,
            window,
            |this, state, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    if let Some(ref mut modal) = this.property_picker_modal {
                        modal.filter_text = state.read(cx).value().to_string();
                        cx.notify();
                    }
                }
            },
        ));

        // 6. 全文自定义后缀输入框回车添加
        subs.push(cx.subscribe_in(
            &custom_fmt_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.add_custom_content_format_from_input(window, cx);
                }
            },
        ));

        // 7. 书签排除目录输入框回车添加
        subs.push(cx.subscribe_in(
            &bm_folder_exclude_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.add_excluded_bookmark_folder_from_input(window, cx);
                }
            },
        ));

        // 8. 自定义排除目录与排除文件类型输入框回车添加
        subs.push(cx.subscribe_in(
            &excl_folder_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.add_excluded_folder_from_input(window, cx);
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &excl_file_pattern_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.add_excluded_file_patterns_from_input(window, cx);
                }
            },
        ));

        // 8b. 本地启动项编辑弹窗任意输入框回车直接保存
        for inp in [
            &pitem_title_input,
            &pitem_target_input,
            &pitem_keywords_input,
            &pitem_args_input,
        ] {
            subs.push(cx.subscribe_in(inp, window, |this, _, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::PressEnter { .. })
                    && this.pinned_item_editor_modal.is_some()
                {
                    this.save_pinned_item_editor(cx);
                }
            }));
        }

        // 8c. 自定义分类弹窗回车直接保存
        subs.push(cx.subscribe_in(&pcat_name_input, window, |this, _, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) && this.pinned_category_modal.is_some() {
                this.save_pinned_category_modal(cx);
            }
        }));

        query_input.update(cx, |st, cx| {
            st.focus(window, cx);
        });

        let calc_initial = eval_quick_calculator(&init_q);
        let init_highlights = extract_highlight_keywords(&init_q);
        let mut view = Self {
            dark,
            accent,
            surface_material: crate::theme_bridge::current_surface_material(),
            query: init_q,
            folder_scope: init_scope,
            pending_scope_from_picker: None,
            pending_hide_after_open: false,
            folder_picker_open: false,
            search_mode: "name",
            category: "all",
            content_sub_scope: None,
            pinned: false,
            window_visible: true,
            shown_at: Instant::now(),
            hidden_at: None,
            warm_trimmed_after_hide: false,
            placement_ready: false,
            placement_save_epoch: 0,
            inspector_open: false,
            active_web_engine_id: None,
            web_quick_picker_open: false,
            web_engine_editor: None,
            syntax_help_open: false,
            syntax_tab: "all",
            prefs_drawer_open: std::env::args().any(|a| a == "--search-prefs"),
            prefs_active_tab: "view",
            prefs_expanded_format_cats: HashSet::new(),
            prefs_layout_section_expanded: false,
            cat_more_menu_open: false,
            status_menu_open: false,
            syntax_completion_idx: 0,
            syntax_completion_dismissed_query: String::new(),
            history_dropdown_open: false,
            history_active_idx: 0,
            pinned_popover_open: false,
            pinned_editor_modal: None,
            pinned_item_editor_modal: None,
            pinned_item_ctx_menu: None,
            pending_pitem_target_from_picker: None,
            home_section_drag: None,
            pinned_item_card_drag: None,
            last_pinned_launch_guard: None,
            active_pinned_category_id: String::new(),
            pinned_category_drag: None,
            pinned_category_ctx_menu: None,
            pinned_category_modal: None,
            context_menu: None,
            context_menu_active_idx: 0,
            inline_rename: None,
            restore_query_focus: false,
            results_focus: cx.focus_handle(),
            recycling: false,
            selection: batch::Selection::default(),
            batch: None,
            batch_input,
            column_manager_modal: None,
            property_picker_modal: None,
            columns_config: SearchColumnsConfig::load_from_default_path(),
            column_menu: None,
            column_resize_drag: None,
            column_reorder_drag: None,
            last_resolved_widths: HashMap::new(),
            viewport: VirtualViewportStore::default(),
            vscroll_row_pos: 0.0,
            var_vscroll_px: 0.0,
            last_var_prefix_tops: Vec::new(),
            vscroll_drag: None,
            hscroll_px: 0.0,
            hscroll_drag: None,
            table_body_hovered: false,
            vscroll_gutter_hovered: false,
            hscroll_gutter_hovered: false,
            measured_table_h: Arc::new(AtomicU32::new(0)),
            measured_table_x: Arc::new(AtomicU32::new(0)),
            measured_table_y: Arc::new(AtomicU32::new(0)),
            measured_vtrack_y: Arc::new(AtomicU32::new(0)),
            measured_vtrack_h: Arc::new(AtomicU32::new(0)),
            measured_htrack_x: Arc::new(AtomicU32::new(0)),
            measured_htrack_w: Arc::new(AtomicU32::new(0)),
            last_available_table_w: 800.0,
            last_max_hscroll_px: 0.0,
            estimated_table_h: 420.0,
            viewport_page_throttle_pending: false,
            last_drag_page_fetch: None,
            cat_scroll_x: 0.0,
            cat_reorder_drag: None,
            result_order_drag: None,
            cat_context_menu: None,
            measured_cat_x: Arc::new(AtomicU32::new(0)),
            measured_cat_y: Arc::new(AtomicU32::new(0)),
            prop_cache: ViewportPropertyCache::default(),
            selected_idx: None,
            elapsed_ms: 0,
            total_indexed: 0,
            searching: false,
            service_initializing: false,
            rebuilding_index: false,
            query_seq: 0,
            debounce_seq: 0,
            cancel_heal_budget_seq: 0,
            history_record_seq: 0,
            main_query_arrived_for_seq: 0,
            progressive_scan: None,
            content_scan_paused: None,
            scan_progress: None,
            last_excluded_undo_path: None,
            last_excluded_undo_file_pattern: None,
            error_banner: None,
            action_notice: None,
            calc_result: calc_initial,
            calc_copied_until: None,
            calc_copied_label: None,
            results: Vec::new(),
            highlight_keywords: init_highlights,
            region: tools3000_settings_model::region::RegionProfile::Global,
            settings: SearchUserSettings::default(),
            initial_settings_loaded: false,
            local_empty_query_override: None,
            settings_fetch_singleflight: SettingsFetchSingleflight::default(),
            db_stats: DbStatsInfo::default(),
            db_stats_loaded: false,
            db_stats_fetch_in_flight: false,
            search_history: Vec::new(),
            drives: Vec::new(),
            last_recorded_query: String::new(),
            last_index_generation: None,
            last_live_refresh_at: Instant::now(),
            live_watch_guard: LiveWatchRefreshGuard::default(),
            icon_cache: HashMap::new(),
            icon_cache_lru: VecDeque::new(),
            icon_in_flight: HashSet::new(),
            micro_guides: crate::views::micro_guide::MicroGuideStore::default(),
            search_home_guide_visible: !is_ipc_connected(),
            search_home_guide_counted: false,
            async_queue,
            pump_active: false,
            query_input,
            rename_input,
            prop_search_input,
            pin_name_input,
            pin_query_input,
            pin_folder_input,
            pitem_title_input,
            pitem_target_input,
            pitem_keywords_input,
            pitem_args_input,
            pcat_name_input,
            custom_fmt_input,
            bm_folder_exclude_input,
            excl_folder_input,
            excl_file_pattern_input,
            web_eng_name_input,
            web_eng_kw_input,
            web_eng_url_input,
            list_scroll_handle: ScrollHandle::new(),
            prefs_scroll_handle: ScrollHandle::new(),
            last_locale_code: i18n::locale_code(),
            on_hidden_callback: None,
            _subscriptions: subs,
        };

        notify_search_window_shown_only();
        view.sync_input_placeholder(window, cx);
        view.fetch_remote_settings(true, cx);
        view.fetch_pinned_state(cx);
        view.fetch_search_history(cx);
        view.fetch_db_stats(cx);
        view.fetch_system_drives(cx);
        view.fetch_micro_guides(cx);
        view.start_live_watch_loop(cx);
        // Issue #318：联机冷启且当前为空输入无目录作用域时，等待首次 search.getSettings 回包后再决定
        // 展示「快捷启动页」还是「全部文件」，彻底杜绝本地默认值 empty_query_show_all=true 抢跑拉全盘列表！
        if !should_defer_initial_empty_search(
            is_ipc_connected(),
            &view.query,
            view.folder_scope.is_some(),
            view.initial_settings_loaded,
        ) {
            view.trigger_search(cx);
        }
        // 独立预览模式兜底：若外部宿主未显式调用 mark_placement_restored，350ms 后自动解锁位置记忆
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(350))
                .await;
            let _ = weak.update(cx, |this, _| {
                this.placement_ready = true;
            });
        })
        .detach();
        view
    }

    // ── 对外约定公共接口（100% 兼容 main.rs）────────────────────────────────

    pub fn mark_placement_restoring(&mut self) {
        self.placement_ready = false;
    }

    pub fn mark_placement_restored(&mut self) {
        self.placement_ready = true;
    }

    pub fn is_visible_and_active_toggle_candidate(&self) -> bool {
        self.window_visible && self.shown_at.elapsed() <= Duration::from_millis(900)
    }

    pub fn refocus_query_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let should_select_all = !self.query.is_empty();
        self.query_input.update(cx, |st, cx| {
            st.focus(window, cx);
            if should_select_all {
                st.select_all(window, cx);
            }
        });
    }

    /// 全局搜索热键在搜索窗口已处于当前虚拟桌面前台时二次按下的语义仲裁：
    /// - 若用户明确选中了某条结果行（`selected_idx == Some(idx)`）-> 触发 QuickLook 快速预览并返回 `true`（保持搜索窗开启）
    /// - 若未选中任何结果行（`selected_idx == None`）-> 返回 `false`，由宿主保存窗口位置并关闭/隐藏搜索窗口！
    pub fn handle_search_hotkey_when_foreground(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(idx) = self.selected_idx {
            if let Some(hit) = self.hit_cloned(idx) {
                self.quick_look_hit(&hit, true, cx);
                return true;
            }
        }
        false
    }

    pub fn focus_and_apply_query(
        &mut self,
        initial_query: Option<String>,
        scope_already_triggered: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.window_visible = true;
        self.shown_at = Instant::now();
        self.hidden_at = None;
        self.warm_trimmed_after_hide = false;
        self.selected_idx = None;
        self.context_menu = None;
        self.column_menu = None;
        self.column_resize_drag = None;
        self.column_reorder_drag = None;
        self.cat_reorder_drag = None;
        self.result_order_drag = None;
        self.home_section_drag = None;
        self.pinned_item_card_drag = None;
        self.pinned_item_ctx_menu = None;
        self.pinned_item_editor_modal = None;
        self.pinned_category_drag = None;
        self.pinned_category_ctx_menu = None;
        self.pinned_category_modal = None;
        self.cat_context_menu = None;
        self.cat_more_menu_open = false;
        self.status_menu_open = false;
        self.history_dropdown_open = false;
        self.pinned_popover_open = false;
        notify_search_window_shown_only();
        let next_q_preview = initial_query.as_deref().unwrap_or(self.query.as_str());
        if self.initial_settings_loaded
            && should_warmup_service_on_window_show(
                &self.settings,
                next_q_preview,
                self.folder_scope.is_some(),
                self.category,
                self.search_mode,
            )
        {
            request_search_service_warmup();
        }
        self.fetch_remote_settings(false, cx);
        self.fetch_pinned_state(cx);
        self.fetch_db_stats(cx);
        self.fetch_search_history(cx);
        self.search_home_guide_counted = false;
        self.fetch_micro_guides(cx);

        let mut had_non_empty_initial_query = false;
        if let Some(q) = initial_query {
            if !q.is_empty() {
                had_non_empty_initial_query = true;
                self.query = q.clone();
                self.query_input.update(cx, |st, cx| {
                    st.set_value(q, window, cx);
                });
                self.trigger_search(cx);
            }
        } else if self.settings.clear_query_on_show && !self.query.is_empty() {
            self.query.clear();
            self.query_input.update(cx, |st, cx| {
                st.set_value(String::new(), window, cx);
            });
            self.trigger_search(cx);
        } else if !scope_already_triggered
            && !self.has_any_rows()
            && !should_defer_initial_empty_search(
                is_ipc_connected(),
                &self.query,
                self.folder_scope.is_some(),
                self.initial_settings_loaded,
            )
            && (self.settings.empty_query_show_all
                || !self.query.trim().is_empty()
                || self.folder_scope.is_some())
        {
            // 隐藏释放会话缓冲后，再次呼出搜索无缝恢复全量/当前检索视图
            self.trigger_search(cx);
        } else if !scope_already_triggered
            && (!self.query.trim().is_empty()
                || self.folder_scope.is_some()
                || self.settings.empty_query_show_all)
        {
            // 温和同步增量变动
            if is_ipc_connected() {
                call_rpc_fire_and_forget("search", "search.sync", json!({}));
            }
        }
        self.sync_input_placeholder(window, cx);
        let should_select_all = !had_non_empty_initial_query && !self.query.is_empty();
        self.query_input.update(cx, |st, cx| {
            st.focus(window, cx);
            if should_select_all {
                st.select_all(window, cx);
            }
        });
        cx.notify();
    }

    /// 同步活动目录作用域胶囊（仅当目标目录与当前不同时刷新重搜，返回是否已触发重搜）
    pub fn apply_folder_scope(
        &mut self,
        folder_scope: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let normalized = folder_scope
            .as_deref()
            .and_then(normalize_folder_scope_path);
        if self.folder_scope == normalized {
            return false;
        }
        self.folder_scope = normalized;
        if self.folder_scope.is_some()
            && (self.category == "app" || self.category == "bookmark" || self.category == "system")
        {
            self.category = "all";
        }
        self.sync_input_placeholder(window, cx);
        self.trigger_search(cx);
        cx.notify();
        true
    }

    pub fn release_transient_caches(&mut self, cx: &mut Context<Self>) {
        self.icon_cache.clear();
        self.icon_cache.shrink_to_fit();
        self.icon_cache_lru.clear();
        self.icon_cache_lru.shrink_to_fit();
        self.prop_cache.clear_all();
        if !self.window_visible {
            self.close_active_viewport_session();
            self.results.clear();
            self.results.shrink_to_fit();
            self.selected_idx = None;
            self.vscroll_row_pos = 0.0;
            self.var_vscroll_px = 0.0;
            self.hscroll_px = 0.0;
        }
        cx.notify();
    }

    fn insert_icon_cache_lru(&mut self, key: String, img_opt: Option<Arc<Image>>) {
        if self.icon_cache.contains_key(&key) {
            self.icon_cache_lru.retain(|k| k != &key);
        } else {
            while self.icon_cache.len() >= ICON_CACHE_MAX_ENTRIES {
                let Some(evict_k) = self.icon_cache_lru.pop_front() else {
                    break;
                };
                self.icon_cache.remove(&evict_k);
            }
        }
        self.icon_cache_lru.push_back(key.clone());
        self.icon_cache.insert(key, img_opt);
    }

    /// L0 隐藏 30s 后温瘦身：保留首屏前 24 条结果与 Top-64 热点图标，兼顾再次呼出 0 闪烁与低堆内存占用
    fn trim_warm_hidden_caches(&mut self, cx: &mut Context<Self>) {
        self.warm_trimmed_after_hide = true;
        while self.icon_cache_lru.len() > SEARCH_WARM_KEEP_ICONS {
            if let Some(evict_k) = self.icon_cache_lru.pop_front() {
                self.icon_cache.remove(&evict_k);
            }
        }
        self.icon_cache.shrink_to_fit();
        self.icon_cache_lru.shrink_to_fit();
        self.prop_cache.trim_to(SEARCH_WARM_KEEP_ICONS);
        if self.results.len() > SEARCH_WARM_KEEP_RESULTS {
            self.results.truncate(SEARCH_WARM_KEEP_RESULTS);
            self.results.shrink_to_fit();
            if self.selected_idx.is_some_and(|i| i >= self.results.len()) {
                self.selected_idx = None;
            }
        }
        cx.notify();
    }

    /// 注入宿主窗口隐藏状态同步回调（失焦、ESC、标题栏 × 或 toggle 隐藏时同步更新宿主权威逻辑态与 epoch）
    pub fn set_on_hidden_callback(&mut self, cb: Arc<dyn Fn() + Send + Sync>) {
        self.on_hidden_callback = Some(cb);
    }

    fn mark_window_hidden_state(&mut self, cx: &mut Context<Self>) {
        if let Some(cb) = &self.on_hidden_callback {
            cb();
        }
        if self.window_visible && self.placement_ready {
            save_search_window_placement(SEARCH_WINDOW_TITLE);
        }
        self.window_visible = false;
        self.hidden_at = Some(Instant::now());
        self.warm_trimmed_after_hide = false;
        self.context_menu = None;
        self.column_menu = None;
        self.column_resize_drag = None;
        self.column_reorder_drag = None;
        self.cat_reorder_drag = None;
        self.result_order_drag = None;
        self.home_section_drag = None;
        self.pinned_item_card_drag = None;
        self.pinned_item_ctx_menu = None;
        self.pinned_item_editor_modal = None;
        self.pinned_category_drag = None;
        self.pinned_category_ctx_menu = None;
        self.pinned_category_modal = None;
        self.cat_context_menu = None;
        self.vscroll_drag = None;
        self.hscroll_drag = None;
        self.history_dropdown_open = false;
        self.pinned_popover_open = false;
        self.selection = batch::Selection::default();
        if !self.batch.as_ref().is_some_and(|b| b.busy) { self.batch = None; }
        self.inline_rename = None;
        self.restore_query_focus = false;
        self.column_manager_modal = None;
        self.property_picker_modal = None;
        self.pinned_editor_modal = None;
        self.pending_scope_from_picker = None;
        self.pending_hide_after_open = false;
        self.folder_picker_open = false;
        self.stop_active_search(cx);
        // 仅关闭服务端分页会话（不 0ms 暴清图标与首屏前 24 条结果，连续高频 Alt+Space 零闪烁；30s 后由温瘦身回收）
        self.close_active_viewport_session();
        if self.results.len() > SEARCH_WARM_KEEP_RESULTS {
            self.results.truncate(SEARCH_WARM_KEEP_RESULTS);
            self.results.shrink_to_fit();
            if self.selected_idx.is_some_and(|i| i >= self.results.len()) {
                self.selected_idx = None;
            }
        }
        self.vscroll_row_pos = 0.0;
        self.var_vscroll_px = 0.0;
        self.hscroll_px = 0.0;
        if is_ipc_connected() {
            call_rpc_fire_and_forget("search", "search.windowHidden", json!({}));
        }
    }

    pub fn on_hidden_by_toggle(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.mark_window_hidden_state(cx);
    }

    // ── 统一行访问器与全规模虚拟视口按需分页拉取（SSOT）───────────────────────

    #[inline]
    pub(super) fn total_row_count(&self) -> usize {
        if self.viewport.active {
            self.viewport.total_len()
        } else {
            self.results.len()
        }
    }

    #[inline]
    pub(super) fn has_any_rows(&self) -> bool {
        self.total_row_count() > 0
    }

    #[inline]
    pub(super) fn hit_at(&self, idx: usize) -> Option<&SearchHit> {
        if self.viewport.active {
            self.viewport.get(idx)
        } else {
            self.results.get(idx)
        }
    }

    #[inline]
    pub(super) fn hit_cloned(&self, idx: usize) -> Option<SearchHit> {
        self.hit_at(idx).cloned()
    }

    /// 物理轨道实测高度唯一事实源（优先读右侧 `search-vscroll-track` 真实高度，次选 `body_viewport` 实测高，兜底估算高）
    pub(super) fn effective_vscroll_track_height(&self) -> f32 {
        let track_h = f32::from_bits(self.measured_vtrack_h.load(AtomicOrdering::Relaxed));
        if track_h.is_finite() && track_h >= 64.0 {
            return track_h;
        }
        let body_h = f32::from_bits(self.measured_table_h.load(AtomicOrdering::Relaxed));
        if body_h.is_finite() && body_h >= 64.0 {
            body_h
        } else {
            self.estimated_table_h.max(120.0)
        }
    }

    pub(super) fn effective_table_content_height(&self) -> f32 {
        (self.effective_vscroll_track_height() - TABLE_BODY_PAD_Y * 2.0).max(60.0)
    }

    pub(super) fn collect_sample_hits_for_autofit(&self, max_items: usize) -> Vec<SearchHit> {
        if self.viewport.active {
            self.viewport.collect_sample_hits(max_items)
        } else {
            self.results.iter().take(max_items).cloned().collect()
        }
    }

    fn close_active_viewport_session(&mut self) {
        let sid = self.viewport.session_id;
        self.viewport.reset();
        self.viewport_page_throttle_pending = false;
        if sid != 0 && is_ipc_connected() {
            call_rpc_fire_and_forget("search", "search.closeViewport", json!({ "sessionId": sid }));
        }
    }

    pub(super) fn ensure_viewport_pages_loaded(
        &mut self,
        row_range: Range<usize>,
        cx: &mut Context<Self>,
    ) {
        if !self.viewport.active || self.viewport.session_id == 0 || !is_ipc_connected() {
            return;
        }
        let now = Instant::now();
        // 自动回收超期滞留的在途页，确保任何瞬态 RPC 抖动都不会留下永久空白骨架行
        self.viewport.prune_expired_in_flight(now);
        let missing = self.viewport.missing_pages_for_range(row_range);
        if missing.is_empty() {
            return;
        }

        // 高速拖拽滚动条时采用 45ms 前缘+后缘节流（而非完全阻断拉页！），
        // 拖拽过程中实时 20Hz 铺出真实数据，松手立刻 0ms 补全当前视口，彻底告别整屏空白。
        if self.vscroll_drag.is_some() {
            let within_cooldown = self
                .last_drag_page_fetch
                .is_some_and(|t| now.saturating_duration_since(t) < Duration::from_millis(45));
            if within_cooldown {
                if !self.viewport_page_throttle_pending {
                    self.viewport_page_throttle_pending = true;
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(45))
                            .await;
                        let _ = this.update(cx, |view, cx| {
                            view.viewport_page_throttle_pending = false;
                            cx.notify();
                        });
                    })
                    .detach();
                }
                return;
            }
            self.last_drag_page_fetch = Some(now);
        }

        let seq = self.query_seq;
        let sid = self.viewport.session_id;
        let q = self.async_queue.clone();
        self.ensure_async_pump(cx);
        let batch_cap = if self.vscroll_drag.is_some() { 2 } else { 4 };
        for page_idx in missing.into_iter().take(batch_cap) {
            self.viewport.pages_in_flight.insert(page_idx, now);
            let offset = page_idx.saturating_mul(VIEWPORT_PAGE_SIZE);
            let q_slot = q.clone();
            call_rpc(
                "search",
                "search.fetchViewportPage",
                json!({
                    "sessionId": sid,
                    "offset": offset,
                    "limit": VIEWPORT_PAGE_SIZE,
                }),
                move |val| {
                    let stale = val.get("stale").and_then(Value::as_bool).unwrap_or(false)
                        || !val.get("success").and_then(Value::as_bool).unwrap_or(false);
                    let total_matched = parse_u64_field(&val, "totalMatched") as usize;
                    let items: Vec<SearchHit> = val
                        .get("results")
                        .and_then(Value::as_array)
                        .map(|arr| arr.iter().filter_map(parse_hit_from_json).collect())
                        .unwrap_or_default();
                    Self::push_async(
                        &q_slot,
                        AsyncUiUpdate::ViewportPageLoaded {
                            seq,
                            session_id: sid,
                            page_idx,
                            total_matched,
                            items,
                            stale,
                        },
                    );
                },
            );
        }
    }

    fn ensure_row_visible_vscroll(&mut self, target_row: usize) {
        let total = self.total_row_count();
        if total == 0 {
            self.vscroll_row_pos = 0.0;
            return;
        }
        let row_stride = table_row_stride(self.settings.density) as f64;
        let vp_rows = ((self.effective_table_content_height() as f64) / row_stride).max(1.0);
        let max_top = ((total as f64) - vp_rows).max(0.0);
        let row_f = target_row as f64;
        if row_f < self.vscroll_row_pos {
            self.vscroll_row_pos = row_f.clamp(0.0, max_top);
        } else if row_f + 1.0 > self.vscroll_row_pos + vp_rows {
            self.vscroll_row_pos = (row_f + 1.0 - vp_rows).clamp(0.0, max_top);
        }
    }

    pub fn handle_host_event(
        &mut self,
        event: &str,
        payload: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            "appearance:changed" => {
                if let Some(sc) = payload.get("uiScale").and_then(Value::as_str) {
                    apply_appearance_ui_scale_update(sc, Some(window), cx);
                    cx.notify();
                }
            }
            "search:settingsChanged" => {
                if let Some(ps) = payload.get("previewShortcut").and_then(Value::as_str) {
                    self.settings.preview_shortcut = ps.trim().to_string();
                }
                self.fetch_remote_settings(false, cx);
                cx.notify();
            }
            "tools3000:setFolderScope" => {
                let raw = payload
                    .get("path")
                    .or_else(|| payload.get("folderScope"))
                    .or_else(|| payload.get("folderPath"))
                    .and_then(Value::as_str)
                    .map(String::from)
                    .or_else(|| payload.as_str().map(String::from));
                self.apply_folder_scope(raw, window, cx);
            }
            "tools3000:focusSearch" => {
                self.focus_and_apply_query(None, false, window, cx);
            }
            "tools3000:searchWindowHidden" => {
                self.on_hidden_by_toggle(window, cx);
            }
            "tools3000:triggerQuickLook" => {
                self.quick_look_selected(true, cx);
            }
            "tools3000:syncQuickLook" => {
                self.quick_look_selected(false, cx);
            }
            "tools3000:stepQuickLook" => {
                let delta = payload
                    .as_i64()
                    .or_else(|| payload.get("delta").and_then(Value::as_i64))
                    .unwrap_or(1);
                if self.has_any_rows() {
                    let step = if delta < 0 { -1isize } else { 1isize };
                    self.move_selection_wrapped(step, cx);
                    self.quick_look_selected(false, cx);
                }
            }
            _ => {}
        }
    }

    pub fn set_appearance(
        &mut self,
        dark: bool,
        accent: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mat = crate::theme_bridge::current_surface_material();
        if self.dark == dark && self.accent == accent && self.surface_material == mat {
            return;
        }
        self.dark = dark;
        self.accent = accent.clone();
        self.surface_material = mat;
        apply_gpui_theme(dark, &accent, Some(window), cx);
        crate::host_router::push_host_command(crate::host_router::HostUiCommand::SetAppearance {
            dark: Some(dark),
            accent: Some(accent),
            surface_material: Some(mat.as_str().to_string()),
            ui_scale: None,
            lang: None,
            resolved_lang: None,
            active_custom_pack_id: None,
            is_rtl: None,
        });
        cx.notify();
    }

    pub fn sync_appearance_from_host(
        &mut self,
        dark: bool,
        accent: String,
        material: crate::theme_bridge::SurfaceMaterial,
        cx: &mut Context<Self>,
    ) {
        if self.dark == dark && self.accent == accent && self.surface_material == material {
            return;
        }
        self.dark = dark;
        self.accent = accent;
        self.surface_material = material;
        cx.notify();
    }

}

#[cfg(test)]
mod tests {
    use super::*;
    use super::query_pipeline::{
        resolve_empty_query_show_all_with_override,
        should_reject_viewport_open_for_empty_start_page,
    };

    #[test]
    fn rename_selects_stem_or_complete_directory_and_dotfile() {
        for (name, directory, stem) in [
            ("项目报告.pdf", false, "项目报告"),
            ("archive.tar.gz", false, "archive.tar"),
            (".gitignore", false, ".gitignore"),
            ("文档.2026", true, "文档.2026"),
            ("README", false, "README"),
        ] {
            assert_eq!(&name[..rename_stem_end(name, directory)], stem);
        }
    }

    #[test]
    fn canonical_backend_search_mode_never_emits_invalid_filename_token() {
        assert_eq!(canonical_backend_search_mode("name"), "name");
        assert_eq!(canonical_backend_search_mode("filename"), "name");
        assert_eq!(canonical_backend_search_mode("content"), "content");
        assert_eq!(canonical_backend_search_mode("both"), "both");
    }

    #[test]
    fn path_query_tokenizer_splits_backslash_and_whitespace() {
        assert!(query_requests_path_match("项目\\设计稿"));
        assert!(!query_requests_path_match("项目 设计稿"));
        assert_eq!(
            tokenize_search_query("项目\\设计稿"),
            vec!["项目".to_string(), "设计稿".to_string()]
        );
    }

    #[test]
    fn escape_dismiss_requires_unmodified_escape_key() {
        assert!(should_dismiss_on_escape("escape", false, false, false));
        assert!(should_dismiss_on_escape("Escape", false, false, false));
        assert!(!should_dismiss_on_escape("escape", true, false, false));
        assert!(!should_dismiss_on_escape("escape", false, true, false));
        assert!(!should_dismiss_on_escape("enter", false, false, false));
    }

    #[test]
    fn quick_calculator_evaluates_math_functions_radix_and_units() {
        let r1 = eval_quick_calculator("(12 + 8) * 3 - 4 / 2").expect("arith");
        assert_eq!(r1.copy_value, "58");
        assert_eq!(r1.equation_text, "(12 + 8) * 3 - 4 / 2 = 58");

        let r2 = eval_quick_calculator("0.1 + 0.2").expect("float precision");
        assert_eq!(r2.copy_value, "0.3");

        let r3 = eval_quick_calculator("sqrt(144) + abs(-5) + log10(100)").expect("funcs");
        assert_eq!(r3.copy_value, "19");

        let r4 = eval_quick_calculator("2^10").expect("power");
        assert_eq!(r4.copy_value, "1024");

        let r5 = eval_quick_calculator("255 to hex").expect("radix hex");
        assert_eq!(r5.display_value, "0xFF");
        assert_eq!(r5.bases.as_ref().unwrap().bin, "0b11111111");

        let r6 = eval_quick_calculator("0xFF").expect("hex literal");
        assert_eq!(r6.copy_value, "255");
        assert_eq!(r6.bases.as_ref().unwrap().hex, "0xFF");

        let r7 = eval_quick_calculator("0b1010 + 6").expect("bin literal");
        assert_eq!(r7.copy_value, "16");

        let r8 = eval_quick_calculator("1024mb to gb").expect("storage unit");
        assert_eq!(r8.display_value, "1 GB");

        let r9 = eval_quick_calculator("37c to f").expect("temp unit");
        assert_eq!(r9.display_value, "98.6 °F");

        let r10 = eval_quick_calculator("cos(0) + sin(0)").expect("trig");
        assert_eq!(r10.copy_value, "1");

        let r11 = eval_quick_calculator("ln(e)").expect("ln(e)");
        assert_eq!(r11.copy_value, "1");
    }

    #[test]
    fn quick_calculator_supports_new_scientific_functions_and_yard_unit() {
        assert_eq!(eval_quick_calculator("sign(-42)").unwrap().copy_value, "-1");
        assert_eq!(eval_quick_calculator("sign(0)").unwrap().copy_value, "0");
        assert_eq!(eval_quick_calculator("sign(99)").unwrap().copy_value, "1");
        assert_eq!(eval_quick_calculator("trunc(-3.9)").unwrap().copy_value, "-3");
        assert_eq!(eval_quick_calculator("trunc(4.8)").unwrap().copy_value, "4");
        assert_eq!(eval_quick_calculator("atan2(0, 1)").unwrap().copy_value, "0");
        assert_eq!(eval_quick_calculator("sinh(0)").unwrap().copy_value, "0");
        assert_eq!(eval_quick_calculator("cosh(0)").unwrap().copy_value, "1");
        assert_eq!(eval_quick_calculator("tanh(0)").unwrap().copy_value, "0");
        assert_eq!(eval_quick_calculator("10yd to m").unwrap().display_value, "9.144 m");
        assert_eq!(eval_quick_calculator("1 yd to ft").unwrap().display_value, "3 ft");
    }

    #[test]
    fn quick_calculator_never_false_positives_on_files_dates_ips_or_plain_numbers() {
        assert!(eval_quick_calculator("2026-12-03").is_none());
        assert!(eval_quick_calculator("2026/12/03").is_none());
        assert!(eval_quick_calculator("192.168.1.1").is_none());
        assert!(eval_quick_calculator("v1.2.3").is_none());
        assert!(eval_quick_calculator("12345").is_none());
        assert!(eval_quick_calculator("项目\\设计稿").is_none());
        assert!(eval_quick_calculator("README.md").is_none());
        assert!(eval_quick_calculator("ext:png").is_none());
        assert!(eval_quick_calculator("app:code").is_none());
    }

    #[test]
    fn windows_filetime_formats_accurately_for_utc_and_local() {
        // 2026-12-14 01:30:00 UTC => Unix 1797211800 => FILETIME = 116444736000000000 + 1797211800 * 10_000_000
        let unix_secs: u64 = 1_797_211_800;
        let ft = FILETIME_UNIX_EPOCH_TICKS + unix_secs * FILETIME_TICKS_PER_SEC;
        assert_eq!(
            format_windows_filetime_utc(ft).as_deref(),
            Some("2026-12-14 01:30")
        );
        let local = format_windows_filetime_local(ft).expect("local formatted");
        assert_eq!(local.len(), 16);
        assert!(local.starts_with("2026-12-14 ") || local.starts_with("2026-12-13 "));
        assert!(format_windows_filetime_utc(0).is_none());
        assert!(format_windows_filetime_utc(FILETIME_UNIX_EPOCH_TICKS).is_none());
    }

    #[test]
    fn highlight_ranges_handle_ascii_and_cjk_safely() {
        let kws = extract_highlight_keywords("ext:rs 搜索 Report !draft");
        assert_eq!(kws, vec!["搜索".to_string(), "report".to_string()]);

        let text = "年度搜索_Final_REPORT.docx";
        let ranges = compute_highlight_ranges(text, &kws);
        assert_eq!(ranges.len(), 2);
        assert_eq!(&text[ranges[0].clone()], "搜索");
        assert_eq!(&text[ranges[1].clone()], "REPORT");
    }

    #[test]
    fn folder_scope_injection_guards_or_branches() {
        let scope = normalize_folder_scope_path("D:/Work/Proj/").unwrap();
        assert_eq!(scope, "D:\\Work\\Proj");
        let q = apply_folder_scope_to_query("ext:rs | ext:toml", &scope);
        assert_eq!(q, "\"D:\\Work\\Proj\\\" ext:rs | \"D:\\Work\\Proj\\\" ext:toml");
    }

    #[test]
    fn base64_png_data_uri_decodes_to_gpui_image() {
        // 最小合法 1x1 透明 PNG
        let png_uri = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
        let img = decode_icon_data_uri(png_uri).expect("valid png decoded");
        assert_eq!(img.format, ImageFormat::Png);
        assert!(!img.bytes.is_empty());
        assert!(decode_icon_data_uri("").is_none());
    }

    #[test]
    fn categories_and_syntax_guide_cover_full_production_specs() {
        assert_eq!(SEARCH_CATEGORIES.len(), 14);
        assert_eq!(PRIMARY_CATEGORY_VISIBLE_LIMIT, 7);
        let primary_ids: Vec<&str> = SEARCH_CATEGORIES
            .iter()
            .take(PRIMARY_CATEGORY_VISIBLE_LIMIT)
            .map(|c| c.id)
            .collect();
        assert_eq!(
            primary_ids,
            vec!["all", "app", "file", "folder", "bookmark", "system", "content"]
        );
        let sys = SEARCH_CATEGORIES.iter().find(|c| c.id == "system").unwrap();
        assert_eq!(sys.prefix, "cmd:");
        let lnk = SEARCH_CATEGORIES.iter().find(|c| c.id == "shortcut").unwrap();
        assert_eq!(lnk.prefix, "lnk:");
        assert_eq!(detect_explicit_category_from_query("file:report"), Some("file"));
        assert_eq!(strip_leading_category_prefix("file:report"), "report");
        assert!(is_local_only_prefix_query("env", "system"));
        assert_eq!(
            compose_backend_query("env", "system", None, None),
            "cmd:env"
        );
        assert_eq!(detect_explicit_category_from_query("cmd:env"), Some("system"));
        assert_eq!(detect_explicit_category_from_query("lnk:微信"), Some("shortcut"));
        assert_eq!(detect_explicit_category_from_query("shortcut:vscode"), Some("shortcut"));
        assert_eq!(detect_explicit_category_from_query("快捷方式:桌面"), Some("shortcut"));
        assert_eq!(strip_leading_category_prefix("cmd:env"), "env");
        assert_eq!(strip_leading_category_prefix("lnk:微信"), "微信");
        assert_eq!(strip_leading_category_prefix("快捷方式:桌面"), "桌面");
        assert_eq!(
            format_relative_dir_in_scope("D:\\Work\\Sub", Some("D:\\Work")),
            ".\\Sub"
        );
        assert_eq!(localize_index_phase("syncing"), "正在同步变更");
        assert!(SYNTAX_GUIDE_ITEMS.len() >= 41);
        assert!(SYNTAX_GUIDE_ITEMS.iter().any(|i| i.example == "dc:thisweek"));
        assert!(SYNTAX_GUIDE_ITEMS.iter().any(|i| i.example == "wfn:Cargo.toml"));
        assert!(SYNTAX_GUIDE_ITEMS.iter().any(|i| i.example == "后缀:pdf;docx"));
        assert!(SYNTAX_GUIDE_ITEMS.iter().any(|i| i.example == "lnk:code"));
        assert_eq!(
            compose_backend_query("dm:today", "doc", None, None),
            "doc: dm:today"
        );
        assert_eq!(
            compose_backend_query("size:>10mb", "doc", None, None),
            "doc: size:>10mb"
        );
        assert_eq!(
            compose_backend_query("wechat", "shortcut", None, None),
            "lnk: wechat"
        );
        assert_eq!(visual_category_for_ext("server.ts", false), "code");
        assert_eq!(visual_category_for_ext("clip.m2ts", false), "video");
        assert_eq!(visual_category_for_ext("WeChat.lnk", false), "shortcut");
        assert_eq!(visual_category_for_ext("Steam.url", false), "shortcut");
        assert_eq!(SYNTAX_TABS.len(), 5);
        assert_eq!(HOME_QUICK_EXAMPLES.len(), 6);
        assert!(is_initializing_error_text("Search service initializing"));
        assert!(is_initializing_error_text("starting index daemon"));
        assert!(!is_initializing_error_text("permission denied"));
    }

    #[test]
    fn parse_hit_preserves_filetime_snippets_and_never_drops_unlisted_extensions() {
        let ft = FILETIME_UNIX_EPOCH_TICKS + 1_797_211_800u64 * FILETIME_TICKS_PER_SEC;
        let sample = json!({
            "name": "方案.ofd",
            "path": "D:\\Docs\\方案.ofd",
            "isDirectory": false,
            "size": 2048,
            "lastWriteTime": ft,
            "runCount": 4,
            "snippets": [
                { "lineNumber": 12, "lineContent": "第一条命中" },
                { "lineNumber": 48, "lineContent": "第二条命中" }
            ]
        });
        let hit = parse_hit_from_json(&sample).expect("parsed");
        assert_eq!(hit.name, "方案.ofd");
        assert_eq!(hit.run_count, 4);
        assert_eq!(hit.snippets.len(), 2);
        assert_eq!(hit.snippets[0].line_number, 12);
        assert_ne!(hit.modified_label, "全盘索引");
        assert_eq!(hit.modified_label.len(), 16);
    }

    #[test]
    fn explicit_cancel_never_races_against_non_empty_replacement_query() {
        assert!(!should_dispatch_explicit_cancel_before_query(true, false));
        assert!(!should_dispatch_explicit_cancel_before_query(false, false));
        assert!(!should_dispatch_explicit_cancel_before_query(false, true));
        assert!(should_dispatch_explicit_cancel_before_query(true, true));
    }

    #[test]
    fn adaptive_search_debounce_matches_query_tier() {
        assert_eq!(resolve_search_debounce_ms("", "all", "name"), 0);
        assert_eq!(resolve_search_debounce_ms("   ", "all", "name"), 0);
        assert_eq!(resolve_search_debounce_ms("docs\\design", "all", "name"), 65);
        assert_eq!(resolve_search_debounce_ms("content:password", "all", "name"), 180);
        assert_eq!(resolve_search_debounce_ms("report", "content", "name"), 180);
        assert_eq!(resolve_search_debounce_ms("report", "all", "both"), 180);
    }

    #[test]
    fn empty_home_sections_are_hidden_by_default_and_configurable() {
        let def = SearchUserSettings::default();
        assert!(!def.empty_query_show_all);
        assert_eq!(def.empty_query_mode, "quick_launch");
        assert!(def.exclude_system_metadata);
        assert!(!def.style_preset_chosen);
        assert!(def.hidden_categories.is_empty());
        assert!(!def.show_pinned_on_empty);
        assert!(!def.show_history_on_empty);
        assert!(!def.keep_window_resident);
        assert_eq!(def.default_search_mode, "name");
        assert_eq!(def.ranking_profile, "balanced_frecency");
    }

    #[test]
    fn viewport_payload_forwards_max_results_disabled_types_and_independent_excludes() {
        let mut settings = SearchUserSettings::default();
        settings.exclude_hidden = true;
        settings.exclude_system = false;
        settings.max_results = 350;
        settings.disabled_result_types = vec!["bookmark".into(), "web".into()];

        let payload = compose_viewport_open_payload(&settings, 42, "report");
        assert_eq!(payload["excludeHidden"], json!(true));
        assert_eq!(payload["excludeSystem"], json!(false));
        assert_eq!(payload["maxResults"], json!(350));
        assert_eq!(payload["disabledResultTypes"], json!(["bookmark", "web"]));
    }

    #[test]
    fn remote_settings_sync_preserves_custom_max_results_and_detects_all_changes() {
        let mut settings = SearchUserSettings::default();
        let before = RemoteSearchSyncSnapshot::capture(&settings, "name", "all");

        // 顶层 maxResults = 350 不应被 uiPreferences.maxResultLimit = 200 覆写 (P2-3)
        apply_remote_settings_to_struct(
            &mut settings,
            &json!({
                "maxResults": 350,
                "pinyinEnabled": false,
                "excludeHidden": true,
                "excludeSystem": false,
                "iconStyle": "vector",
                "uiPreferences": {
                    "maxResultLimit": 200,
                    "excludeGitAndModules": false
                }
            }),
        );
        assert_eq!(settings.max_results, 350);
        assert!(!settings.pinyin_enabled);
        assert!(settings.exclude_hidden);
        assert!(!settings.exclude_system);
        assert!(!settings.exclude_git_and_modules);
        assert_eq!(settings.icon_style, "vector");

        let after = RemoteSearchSyncSnapshot::capture(&settings, "name", "all");
        assert!(before.needs_requery(&after));
        assert!(before.needs_redraw(&after));

        // 仅修改 iconStyle 或 webSearch 应触发重绘但不强制重搜
        let mut s2 = settings.clone();
        s2.icon_style = "native".into();
        let snap_icon = RemoteSearchSyncSnapshot::capture(&s2, "name", "all");
        assert!(!after.needs_requery(&snap_icon));
        assert!(after.needs_redraw(&snap_icon));
    }

    #[test]
    fn custom_content_formats_clean_stale_disabled_entries_on_add_and_remove() {
        let mut custom = Vec::new();
        let mut disabled = vec!["foo".to_string(), "bar".to_string()];

        let (added, dis_changed) = add_custom_content_formats(&mut custom, &mut disabled, ".FOO, baz");
        assert_eq!(added, 2);
        assert!(dis_changed);
        assert_eq!(custom, vec!["foo".to_string(), "baz".to_string()]);
        assert_eq!(disabled, vec!["bar".to_string()]);

        disabled.push("baz".to_string());
        remove_custom_content_format_entry(&mut custom, &mut disabled, "BAZ");
        assert_eq!(custom, vec!["foo".to_string()]);
        assert_eq!(disabled, vec!["bar".to_string()]);
    }

    #[test]
    fn drive_filter_guard_prevents_deselecting_last_remaining_drive() {
        let all = vec!["C".to_string(), "D".to_string()];
        // 全选态取消 D -> 仅剩 C
        let step1 = toggle_drive_selection(&[], &all, "d").expect("deselect D");
        assert_eq!(step1, vec!["C".to_string()]);
        // 仅剩 C 时再取消 C -> 被护栏拦截，防止反转为全盘
        assert!(toggle_drive_selection(&step1, &all, "c").is_err());
        // 单盘机器全选态取消唯一盘 -> 被护栏拦截
        assert!(toggle_drive_selection(&[], &["C".to_string()], "C").is_err());
        // 重新勾选 D -> 满盘归一化为空数组（全选语义）
        let step2 = toggle_drive_selection(&step1, &all, "D").expect("reselect D");
        assert!(step2.is_empty());
    }

    #[test]
    fn explicit_content_search_never_triggers_on_empty_or_media_categories() {
        // 默认文件名模式下，普通词绝不触发慢速全文扫描
        assert!(!is_effective_content_search("env", "all", "name"));
        assert!(!is_effective_content_search("环境变量", "all", "name"));
        // 显式指定全文分类或 content: 语法必触发
        assert!(is_effective_content_search("环境变量", "content", "name"));
        assert!(is_effective_content_search("content:环境变量", "all", "name"));
        assert!(is_effective_content_search("内容:预算", "all", "name"));
        // 即使在 both 模式下，空输入与视频/图片/音频/压缩包/文件夹/系统/应用/书签也绝不走 500 条正文扫描
        assert!(!is_effective_content_search("", "all", "both"));
        assert!(!is_effective_content_search("video:", "video", "both"));
        assert!(!is_effective_content_search("mp4", "video", "both"));
        assert!(!is_effective_content_search("pic:", "image", "both"));
        assert!(!is_effective_content_search("doc:", "doc", "both"));
        assert!(!is_effective_content_search("env", "system", "both"));
        // 非空文本查询在 both 下保留兼容
        assert!(is_effective_content_search("report", "all", "both"));
        assert!(is_effective_content_search("report", "doc", "both"));
    }

    #[test]
    fn progressive_content_sort_preserves_pinned_system_settings_at_top() {
        let mut pinned = parse_hit_from_json(&json!({
            "name": "编辑系统环境变量",
            "path": "cmd://env",
            "resultType": "command",
            "isSystemSetting": true,
            "topHitPinned": true
        }))
        .unwrap();
        pinned.content_relevance_tier = Some(5);
        let mut file_hit = parse_hit_from_json(&json!({
            "name": ".env",
            "path": "C:\\repo\\.env",
            "resultType": "file",
            "topHitPinned": false
        }))
        .unwrap();
        file_hit.content_relevance_tier = Some(0);
        let mut hits = vec![file_hit, pinned];
        sort_progressive_content_hits(&mut hits);
        assert_eq!(hits[0].name, "编辑系统环境变量");
        assert!(hits[0].top_hit_pinned);
    }

    #[test]
    fn extract_leading_existing_dir_scope_handles_spaces_quotes_and_cjk_safely() {
        let unique = format!(
            "Tools3000_SpaceScope_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        let root = std::env::temp_dir().join(unique);
        // 同时建立同名短前缀兄弟目录 `Adobe` 与 `Adobe Photoshop 2026`，验证防腰斩保护
        let short_prefix_dir = root.join("Program Files").join("Adobe");
        let space_dir = root.join("Program Files").join("Adobe Photoshop 2026");
        let cjk_dir = root.join("项目 资料").join("设计 稿件");
        let sample_file = space_dir.join("banner file.psd");
        std::fs::create_dir_all(&short_prefix_dir).expect("create short_prefix_dir");
        std::fs::create_dir_all(&space_dir).expect("create space_dir");
        std::fs::create_dir_all(&cjk_dir).expect("create cjk_dir");
        std::fs::write(&sample_file, b"demo").expect("create sample_file");

        struct TempDirGuard(PathBuf);
        impl Drop for TempDirGuard {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _guard = TempDirGuard(root);

        let expected_space = normalize_folder_scope_path(&space_dir.to_string_lossy()).unwrap();
        let expected_cjk = normalize_folder_scope_path(&cjk_dir.to_string_lossy()).unwrap();

        // 1. 裸路径 + 尾随空格 -> 提取最长含空格目录，剩余为空
        assert_eq!(
            extract_leading_existing_dir_scope(&format!("{expected_space} ")),
            Some((expected_space.clone(), String::new()))
        );

        // 2. 裸路径 + 空格 + 关键词 -> 提取最长含空格目录并保留剩余查询词
        assert_eq!(
            extract_leading_existing_dir_scope(&format!("{expected_space} psd *.png")),
            Some((expected_space.clone(), "psd *.png".to_string()))
        );

        // 3. 裸路径末尾带反斜杠/正斜杠 + 空格 + 关键词
        assert_eq!(
            extract_leading_existing_dir_scope(&format!("{expected_space}\\ report")),
            Some((expected_space.clone(), "report".to_string()))
        );
        let forward_slash = expected_space.replace('\\', "/");
        assert_eq!(
            extract_leading_existing_dir_scope(&format!("{forward_slash}/ *.psd")),
            Some((expected_space.clone(), "*.psd".to_string()))
        );

        // 4. 双引号包裹路径 + 空格 / 关键词
        assert_eq!(
            extract_leading_existing_dir_scope(&format!("\"{expected_space}\" ")),
            Some((expected_space.clone(), String::new()))
        );
        assert_eq!(
            extract_leading_existing_dir_scope(&format!("\"{expected_space}\" psd")),
            Some((expected_space.clone(), "psd".to_string()))
        );

        // 5. 中文带空格路径（UTF-8 边界安全）
        assert_eq!(
            extract_leading_existing_dir_scope(&format!("{expected_cjk} 方案")),
            Some((expected_cjk, "方案".to_string()))
        );

        // 6. 保护条件：无后续空白（含同名短前缀兄弟目录时绝不腰斩）/ 双引号后无空白 / 普通文件 / 不存在目录绝不误触发
        assert_eq!(extract_leading_existing_dir_scope(&expected_space), None);
        assert_eq!(
            extract_leading_existing_dir_scope(&format!("\"{expected_space}\"")),
            None
        );
        assert_eq!(
            extract_leading_existing_dir_scope(&format!("{} psd", sample_file.to_string_lossy())),
            None
        );
        assert_eq!(
            extract_leading_existing_dir_scope("Z:\\No Such Dir 2026\\Sub psd"),
            None
        );
        assert_eq!(extract_leading_existing_dir_scope("plain query text"), None);
    }

    #[test]
    fn resolve_hit_scope_folder_distinguishes_dirs_files_and_non_disk_items() {
        let dir_hit = parse_hit_from_json(&json!({
            "name": "Adobe Photoshop 2026",
            "path": "C:\\Program Files\\Adobe\\Adobe Photoshop 2026",
            "isDirectory": true,
            "resultType": "file"
        }))
        .unwrap();
        assert_eq!(
            SearchAppView::resolve_hit_scope_folder(&dir_hit).as_deref(),
            Some("C:\\Program Files\\Adobe\\Adobe Photoshop 2026")
        );

        let file_hit = parse_hit_from_json(&json!({
            "name": "banner.psd",
            "path": "C:\\Program Files\\Adobe\\Adobe Photoshop 2026\\banner.psd",
            "isDirectory": false,
            "resultType": "file"
        }))
        .unwrap();
        assert_eq!(
            SearchAppView::resolve_hit_scope_folder(&file_hit).as_deref(),
            Some("C:\\Program Files\\Adobe\\Adobe Photoshop 2026")
        );

        let bm_hit = parse_hit_from_json(&json!({
            "name": "GitHub",
            "path": "https://github.com",
            "resultType": "bookmark"
        }))
        .unwrap();
        assert!(SearchAppView::resolve_hit_scope_folder(&bm_hit).is_none());
    }

    #[test]
    fn settings_fetch_singleflight_coalesces_eight_concurrent_calls_to_one_in_flight_plus_one_trailing() {
        let mut sf = SettingsFetchSingleflight::default();
        assert!(!sf.is_in_flight());

        // 同毫秒爆发 8 次 fetch_remote_settings：仅第 1 次获得在途派发权，其余 7 次折叠为 1 次尾随重跑
        let mut dispatched = 0usize;
        for _ in 0..8 {
            if sf.begin_or_coalesce() {
                dispatched += 1;
            }
        }
        assert_eq!(dispatched, 1);
        assert!(sf.is_in_flight());

        // 第 1 次在途回包后：清空在途标记并精准放行最多 1 次尾随补拉
        assert!(sf.finish_and_take_pending());
        assert!(!sf.is_in_flight());

        // 发起尾随补拉；若期间无新触发，回包后彻底空闲不再重跑
        assert!(sf.begin_or_coalesce());
        assert!(sf.is_in_flight());
        assert!(!sf.finish_and_take_pending());
        assert!(!sf.is_in_flight());

        // 空闲态下无 pending 时调用 finish_and_take_pending 保持幂等安全
        assert!(!sf.finish_and_take_pending());
        assert!(!sf.is_in_flight());
    }

    #[test]
    fn honest_empty_index_state_guards_against_startup_flicker_and_detects_zero_records() {
        // 1. 未拿到 getDbStats 有效回包前绝不误报空库（消除开窗闪烁）
        assert!(!is_honest_empty_index_state(
            true, false, false, false, false, false, false, "idle", 0
        ));

        // 2. 离线态、初始化中、查询中、重建中或正在扫描/同步阶段均不误报空库
        assert!(!is_honest_empty_index_state(
            false, true, false, false, false, false, false, "idle", 0
        ));
        assert!(!is_honest_empty_index_state(
            true, true, true, false, false, false, false, "idle", 0
        ));
        assert!(!is_honest_empty_index_state(
            true, true, false, true, false, false, false, "idle", 0
        ));
        assert!(!is_honest_empty_index_state(
            true, true, false, false, true, false, false, "idle", 0
        ));
        assert!(!is_honest_empty_index_state(
            true, true, false, false, false, true, false, "idle", 0
        ));
        assert!(!is_honest_empty_index_state(
            true, true, false, false, false, false, true, "idle", 0
        ));
        assert!(!is_honest_empty_index_state(
            true, true, false, false, false, false, false, "scanning", 0
        ));

        // 3. 索引记录非空时绝不报空库
        assert!(!is_honest_empty_index_state(
            true, true, false, false, false, false, false, "idle", 128_000
        ));

        // 4. 在线 + 已拿有效 stats + 非扫描/非重建 + phase 为 idle/ready/空 + 0 条记录 => 诚实空库态
        assert!(is_honest_empty_index_state(
            true, true, false, false, false, false, false, "idle", 0
        ));
        assert!(is_honest_empty_index_state(
            true, true, false, false, false, false, false, "ready", 0
        ));
        assert!(is_honest_empty_index_state(
            true, true, false, false, false, false, false, "", 0
        ));
    }

    #[test]
    fn issue_318_empty_query_start_page_guards_cold_start_sync_and_stale_viewport() {
        // 1. 冷启联机且空输入无目录作用域，未收到首次 getSettings 前必须延迟首搜
        assert!(should_defer_initial_empty_search(true, "", false, false));
        assert!(should_defer_initial_empty_search(true, "   ", false, false));
        // 收到首次配置后、带初始词/目录作用域或离线时不延迟
        assert!(!should_defer_initial_empty_search(true, "", false, true));
        assert!(!should_defer_initial_empty_search(true, "report", false, false));
        assert!(!should_defer_initial_empty_search(true, "", true, false));
        assert!(!should_defer_initial_empty_search(false, "", false, false));

        // 2. ViewportOpened 空态守卫：仅当空输入 + 无目录作用域 + all 分类 + 设为快捷启动页时拦截过时全盘回包
        assert!(should_reject_viewport_open_for_empty_start_page("", false, "all", false));
        assert!(should_reject_viewport_open_for_empty_start_page("   ", false, "all", false));
        assert!(!should_reject_viewport_open_for_empty_start_page("", false, "all", true));
        assert!(!should_reject_viewport_open_for_empty_start_page("lnk:", false, "all", false));
        assert!(!should_reject_viewport_open_for_empty_start_page("", true, "all", false));
        assert!(!should_reject_viewport_open_for_empty_start_page("", false, "shortcut", false));

        // 3. RemoteSearchSyncSnapshot 必须感知 empty_query_show_all、exclude_system_metadata、hidden_categories 与启动页子开关变更
        let mut s_all = SearchUserSettings::default();
        s_all.empty_query_show_all = true;
        let snap_all = RemoteSearchSyncSnapshot::capture(&s_all, "name", "all");
        s_all.empty_query_show_all = false;
        let snap_start = RemoteSearchSyncSnapshot::capture(&s_all, "name", "all");
        assert!(snap_all.needs_requery(&snap_start));
        assert!(snap_all.needs_redraw(&snap_start));

        let mut s_meta = s_all.clone();
        s_meta.exclude_system_metadata = false;
        assert!(snap_start.needs_requery(&RemoteSearchSyncSnapshot::capture(&s_meta, "name", "all")));

        let mut s_hid = s_all.clone();
        s_hid.hidden_categories = vec!["code".into()];
        let snap_hid = RemoteSearchSyncSnapshot::capture(&s_hid, "name", "all");
        assert!(!snap_start.needs_requery(&snap_hid));
        assert!(snap_start.needs_redraw(&snap_hid));

        let mut s_pin = s_all.clone();
        s_pin.show_pinned_on_empty = true;
        let snap_pin = RemoteSearchSyncSnapshot::capture(&s_pin, "name", "all");
        assert!(!snap_start.needs_requery(&snap_pin));
        assert!(snap_start.needs_redraw(&snap_pin));

        // 4. 本地点击切换后的短窗口保护：防止在途旧 getSettings 闪回覆盖，一旦远端追平即自动清除保护
        let now = Instant::now();
        let mut ov = Some((false, now));
        assert!(!resolve_empty_query_show_all_with_override(true, &mut ov, now + Duration::from_millis(200)));
        assert!(ov.is_some());
        assert!(!resolve_empty_query_show_all_with_override(false, &mut ov, now + Duration::from_millis(300)));
        assert!(ov.is_none());
        let mut ov_expired = Some((false, now));
        assert!(resolve_empty_query_show_all_with_override(true, &mut ov_expired, now + Duration::from_secs(3)));
        assert!(ov_expired.is_none());
    }

    #[test]
    fn shortcut_hit_parses_metadata_and_supports_disk_scope_and_admin_launch() {
        let hit = parse_hit_from_json(&json!({
            "name": "Visual Studio Code.lnk",
            "path": "C:\\Users\\Demo\\Desktop\\Visual Studio Code.lnk",
            "resultType": "shortcut",
            "isDirectory": false,
            "size": 1536
        }))
        .expect("shortcut parsed");
        assert_eq!(hit.result_type, "shortcut");
        assert_eq!(hit.category, "shortcut");
        assert_eq!(hit.ext_label, "LNK");
        assert!(can_run_as_admin_hit(&hit));
        assert_eq!(
            SearchAppView::resolve_hit_scope_folder(&hit).as_deref(),
            Some("C:\\Users\\Demo\\Desktop")
        );
    }

    #[test]
    fn prefs_first_run_hint_avoids_cold_start_flicker_and_retires_once_discovered() {
        // 联机冷启尚未收到首包配置前绝不提前闪亮，防老用户闪烁
        assert!(!should_show_prefs_first_run_hint(true, false, false, false));
        // 首包落定且从未点过设置 -> 亮起首次主题色胶囊 + 提示点
        assert!(should_show_prefs_first_run_hint(true, true, false, false));
        // 离线预览模式未看过也正常展示首次醒目态
        assert!(should_show_prefs_first_run_hint(false, false, false, false));
        // 设置抽屉已展开或已点击过一次 -> 永久退去首次醒目态，回归低调常驻「设置」胶囊
        assert!(!should_show_prefs_first_run_hint(true, true, false, true));
        assert!(!should_show_prefs_first_run_hint(true, true, true, false));
    }
}
