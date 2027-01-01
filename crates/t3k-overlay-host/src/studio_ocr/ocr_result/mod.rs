//! OCR 原位对比与富文本编辑工作台 (`studio_ocr/ocr_result/` — `Tools3000_OcrResultWindow`)。
//!
//! 1:1 复刻原版 C++ (`main` v1.7.25) 工作台全部能力与视觉微交互：
//! - 标准可调大小无边框窗 (`WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN` + `WS_THICKFRAME`, 最小 `420x280` DIP)；
//! - 动态加载 `dwmapi.dll` (`DwmExtendFrameIntoClientArea` + `DWMSBT_NONE`) 与通用圆角 + 1px 内高光描边；
//! - 顶栏 44px（先从右预留核心动作按钮，余宽给引擎署名 + 多行详情气泡；历史 `>1` 条展示且支持暗色菜单与时间戳）；
//! - 左侧画布 (`canvas_view.rs`)：扣除 30px 上下文条统一坐标系、`0..=len` 跨行/`CleanLayout` 精确划选、
//!   ROI 虚线/实时尺寸引导、译图双击内联改字、四角矢量全览图标与等宽缩放条；
//! - 右侧工作台 (`workbench_pane.rs`)：多行自适应次级条、自适应折行查找替换栏、16px*1.5x 自动折行精确选区/光标/IME、
//!   斑马纹、整行选中 3px 竖条、%02d 行号、原/译双文档隔离与二维表格实时同步；
//! - 底栏：三视图统一表格三按钮、动态复制按钮绿态、高精度离线 OCR 一键下载进度胶囊与独立 `[x]`、左侧快捷引导；
//! - 导出 `render_ocr_workbench_snapshot_to_d2d` 供离线像素级快照共用同一套 D2D 渲染管线。

pub mod canvas_view;
pub mod clipboard_export;
pub mod extras;
pub mod geometry;
pub mod input;
pub mod input_keyboard;
pub mod render;
pub mod rpc_actions;
pub mod tooltip;
pub mod workbench_edit;
pub mod workbench_pane;

use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

pub use self::extras::{
    CanvasBarAction, CanvasBarHitItem, FooterButton, OcrExtractionExtras, OcrHistoryEntry,
    OcrQrCodeHit,
};

use t3k_graphics::{ImageBuf, PixelFormat, RectF, RectI, ThemePalette};
use t3k_logging::{t3k_info, t3k_warn};
use t3k_ocr::policy::paragraph_merge::OcrTextSource;
use t3k_ocr::types::{FloatRect, OcrImage, OcrPageExtraction, OcrResult, PixelRect};
use t3k_ocr::ui::result_window::{
    OcrCanvasImageMetrics, OcrCanvasZoomBarLayout, OcrInPlaceStyle, OcrResultViewMath, OcrViewMode,
    OcrZoomBarButton, WindowChromeButton, WindowChromeButtonsLayout,
};
use t3k_ocr::ui::workbench_doc::{DocumentTextPos, OcrWorkbenchDocument};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_NOTOPMOST, HWND_TOPMOST, IsWindow, IsZoomed, KillTimer, PostMessageW, SW_MAXIMIZE,
    SW_MINIMIZE, SW_RESTORE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetTimer, SetWindowPos,
    ShowWindow,
};

use crate::capture::inplace_translate_flow::{
    OcrLineBox, TranslateSessionState, run_inplace_translate_with_boxes,
};
use crate::capture::pin_window_native::write_unicode_text_to_clipboard;
use crate::capture::pin_windows::apply_restored_pins_from_ledger;
use crate::ipc_client::OverlayIpcClient;
use crate::ledger_restore::{LedgerPinRecord, LedgerRectDto, RestoredPinEntry};
use crate::native_win::{hide_native_window, now_epoch_ms};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::SharedGraphics;
use crate::theme_sync::{OverlayThemeHub, apply_overlay_rounded_corners};

pub const CLASS_OCR_RESULT: &str = "Tools3000_OcrResultWindow";
/// 1:1 对齐 `main:OcrResultStyle.h` 最小窗口尺寸 (`420x280` DIP)。
pub const MIN_WINDOW_W_DIP: i32 = 420;
pub const MIN_WINDOW_H_DIP: i32 = 280;
pub const HEADER_HEIGHT_BASE: f32 = 44.0;
pub const FOOTER_HEIGHT_BASE: f32 = 44.0;
pub const SPLIT_GAP_BASE: f32 = 12.0;

pub const WM_APP_OCR_TRANSLATE_DONE: u32 = 0x8000 + 0x261;
pub const WM_APP_OCR_TEXT_TRANSLATE_DONE: u32 = 0x8000 + 0x262;
pub const WM_APP_OCR_ROI_DONE: u32 = 0x8000 + 0x263;
pub const WM_APP_OCR_REPAINT: u32 = 0x8000 + 0x264;
pub const WM_APP_OCR_VLM_DONE: u32 = 0x8000 + 0x265;
pub const WM_APP_OCR_DROP_DONE: u32 = 0x8000 + 0x266;
pub const WM_APP_OCR_MODEL_STATUS: u32 = 0x8000 + 0x267;
pub const WM_APP_OCR_NOTICE: u32 = 0x8000 + 0x268;

pub const TIMER_COPY_FEEDBACK_ID: usize = 0x501;
pub const TIMER_LOADING_ANIM_ID: usize = 0x502;
pub const TIMER_DEEP_OCR_POLL_ID: usize = 0x503;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderAction {
    HistoryMenu,
    ViewInPlace,
    ViewSplit,
    ViewText,
    ToggleInPlaceStyle,
    CopyAll,
    ExportMd,
    ToggleTable,
    ExportCsv,
    Pin,
    MergeLines,
    Translate,
    ToggleFindReplace,
    PinTop,
    Minimize,
    MaximizeRestore,
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubBarAction {
    Undo,
    Redo,
    RestoreOriginal,
    StripBlanks,
    CollapseSpaces,
    ConvertChineseScript,
    CleanCopy,
    ToggleTextTranslation,
    SpeakTts,
    LookupSearch,
    ToggleTable,
    CopyTableTsv,
    CopyTableMd,
    ExportCsv,
    ToggleFindReplace,
    ToggleRegexMode,
    FindPrev,
    FindNext,
    ReplaceOne,
    ReplaceAll,
    CloseFind,
    CopyBlock(usize),
}

/// 鼠标按下待释放确认的控件标识（实现按住拖离反悔容错，1:1 对齐 `main`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PressedTarget {
    #[default]
    None,
    Header(HeaderAction),
    CanvasBar(CanvasBarAction),
    ZoomBar(OcrZoomBarButton),
    SubBar(SubBarAction),
    Footer(FooterButton),
    LineCopy(usize),
}

#[derive(Debug, Clone)]
pub struct HeaderHitItem {
    pub action: HeaderAction,
    pub rect: FloatRect,
    pub label: String,
    pub active: bool,
    pub enabled: bool,
}

#[derive(Debug, Clone)]
pub struct SubHitItem {
    pub action: SubBarAction,
    pub rect: FloatRect,
    pub label: String,
    pub active: bool,
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FindMatchSpan {
    pub row_idx: usize,
    pub byte_start: usize,
    pub byte_end: usize,
}

/// 异步原位翻译结果暂存表（按 `(generation_token, req_id)` 隔离，杜绝跨代并发覆盖或错配）。
static PENDING_TRANSLATE_RESULTS: OnceLock<
    Mutex<HashMap<(u64, u64), Result<TranslateSessionState, String>>>,
> = OnceLock::new();

fn pending_translate_map()
-> &'static Mutex<HashMap<(u64, u64), Result<TranslateSessionState, String>>> {
    PENDING_TRANSLATE_RESULTS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn store_pending_translate_result(
    generation_token: u64,
    req_id: u64,
    res: Result<TranslateSessionState, String>,
) {
    if let Ok(mut map) = pending_translate_map().lock() {
        if map.len() >= 32 {
            let cutoff = generation_token.saturating_sub(4);
            map.retain(|&(tok, _), _| tok >= cutoff);
        }
        map.insert((generation_token, req_id), res);
    }
}

pub(crate) fn prune_pending_translate_before(min_active_token: u64) {
    if let Ok(mut map) = pending_translate_map().lock() {
        map.retain(|&(tok, _), _| tok >= min_active_token);
    }
}

fn take_pending_translate_result(
    generation_token: u64,
    req_id: u64,
) -> Option<Result<TranslateSessionState, String>> {
    let mut map = pending_translate_map().lock().ok()?;
    map.retain(|&(tok, _), _| tok >= generation_token);
    map.remove(&(generation_token, req_id))
}

fn escape_ci_literal_regex(query: &str) -> String {
    let mut out = String::with_capacity(query.len() + 12);
    out.push_str("(?i)");
    for ch in query.chars() {
        if matches!(
            ch,
            '\\' | '.' | '+' | '*' | '?' | '(' | ')' | '|' | '[' | ']' | '{' | '}' | '^' | '$'
        ) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn escape_regex_replacement_literal(rep: &str) -> String {
    rep.replace('$', "$$")
}

/// OCR 结果工作台原生窗口实例。
#[derive(Debug, Clone)]
pub struct OcrResultWindow {
    pub visible: bool,
    pub maximized: bool,
    pub view_mode: OcrViewMode,
    pub inplace_style: OcrInPlaceStyle,
    pub window_rect: PixelRect,
    pub restore_rect: PixelRect,
    pub zoom: f32,
    pub pan_x: f32,
    pub pan_y: f32,
    pub dpi_scale: f32,
    pub image: Option<OcrImage>,
    pub document: OcrWorkbenchDocument,
    /// 原/译双文档物理隔离：切换译文时备份原文文档（含完整 Undo 栈与行级溯源），互不污染。
    pub text_pane_original_doc: OcrWorkbenchDocument,
    pub text_pane_translated_doc: OcrWorkbenchDocument,
    pub search_query: String,
    pub replace_pattern: String,
    pub generation_token: u64,
    pub hwnd_raw: usize,

    // Phase 3 工作台扩展状态
    pub always_on_top: bool,
    pub active_engine: String,
    pub source_lang_label: String,
    pub target_lang_label: String,
    pub elapsed_ms: i64,
    pub merge_paragraphs: bool,
    pub table_preview_mode: bool,
    pub show_find_bar: bool,
    pub find_focus_field: u8,
    pub find_cursor_char: usize,
    pub replace_cursor_char: usize,
    pub find_select_all: bool,
    pub replace_select_all: bool,
    pub find_matches: Vec<FindMatchSpan>,
    pub find_active_idx: usize,

    pub ocr_lines: Vec<OcrResult>,
    pub ocr_line_boxes: Vec<OcrLineBox>,
    pub canvas_sel_anchor: Option<(usize, usize)>,
    pub canvas_sel_caret: Option<(usize, usize)>,
    pub selected_canvas_lines: Vec<usize>,
    pub hover_canvas_line: Option<usize>,
    pub hover_translated_block: Option<usize>,
    pub is_panning_canvas: bool,
    pub space_pan_key_held: bool,
    pub pan_start_pt: (f32, f32),
    pub pan_start_offset: (f32, f32),
    pub is_marquee_selecting: bool,
    pub marquee_start: (f32, f32),
    pub marquee_curr: (f32, f32),

    pub translate_state: TranslateSessionState,
    pub showing_translated: bool,
    pub peeking_original: bool,
    pub translate_in_flight: bool,

    pub text_anchor: DocumentTextPos,
    pub text_caret: DocumentTextPos,
    pub has_caret: bool,
    pub is_selecting_text: bool,
    pub selected_row_anchor: i32,
    pub selected_row_end: i32,
    pub is_selecting_rows: bool,
    pub text_scroll_y: f32,
    pub text_max_scroll: f32,
    pub text_total_height: f32,

    pub ime_composing: bool,
    pub ime_comp_str: String,
    pub ime_comp_cursor_chars: usize,
    pub pending_high_surrogate: Option<u16>,

    pub hover_header_action: Option<HeaderAction>,
    pub hover_zoom_btn: OcrZoomBarButton,
    pub hover_sub_action: Option<SubBarAction>,
    pub hover_line_index: Option<usize>,
    pub hover_line_copy_btn: Option<usize>,
    pub hover_gutter_row: Option<usize>,
    pub hover_scrollbar: bool,
    pub hover_status_badge: bool,
    pub copied_line_index: Option<usize>,
    pub copied_feedback_until_ms: u64,
    pub copied_selection_flag: bool,
    pub copied_word_flag: bool,
    pub copied_succeeded: bool,
    pub transient_notice: String,
    pub transient_notice_until_ms: u64,
    pub dragging_scrollbar: bool,
    pub scrollbar_drag_offset: f32,

    // Phase 4/5 1:1 补齐状态
    pub history_entries: VecDeque<OcrHistoryEntry>,
    pub active_history_index: usize,
    pub qr_codes: Vec<OcrQrCodeHit>,
    pub engine_sources: Vec<String>,
    pub status_badge: String,
    pub status_detail: String,
    pub regex_mode: bool,
    pub roi_selecting: bool,
    pub is_loading_state: bool,
    pub loading_busy: bool,
    pub loading_spin_angle: f32,
    pub vlm_in_flight: bool,
    pub roi_in_flight: bool,
    pub drop_in_flight: bool,

    // 离线高精度 OCR 升级胶囊状态机
    pub deep_ocr_installed: bool,
    pub deep_ocr_downloading: bool,
    pub deep_ocr_error: bool,
    pub deep_ocr_progress: u8,
    pub deep_ocr_rerunning: bool,
    pub deep_ocr_dismissed: bool,
    pub deep_ocr_poll_in_flight: bool,

    // 译图内联改字状态
    pub editing_translated_block: Option<usize>,
    pub editing_translated_text: String,
    pub inline_edit_caret: usize,
    pub inline_edit_select_all: bool,

    pub hover_canvas_bar: Option<CanvasBarAction>,
    pub hover_qr_index: Option<usize>,
    pub hover_footer_btn: FooterButton,
    pub pressed_target: PressedTarget,
    pub middle_down_pt: Option<(f32, f32)>,
    pub is_char_selecting_canvas: bool,
    pub geometry_initialized: bool,
    pub resize_move_start_rect: PixelRect,

    pub(crate) cached_source_bgra: Option<ImageBuf>,
    pub(crate) cached_header_items: Vec<HeaderHitItem>,
    pub(crate) cached_status_badge_rect: FloatRect,
    pub(crate) cached_canvas_bar_items: Vec<CanvasBarHitItem>,
    pub(crate) cached_inline_edit_rect: FloatRect,
    pub(crate) cached_sub_items: Vec<SubHitItem>,
    pub(crate) cached_sub_bar_height: f32,
    pub(crate) cached_find_bar_height: f32,
    pub(crate) cached_block_copy_rects: Vec<(usize, FloatRect)>,
    pub(crate) cached_row_rects: Vec<(usize, FloatRect)>,
    pub(crate) cached_row_metrics: Vec<(usize, f32, f32)>,
    pub(crate) cached_find_rect: FloatRect,
    pub(crate) cached_replace_rect: FloatRect,
    pub(crate) cached_scrollbar_track: FloatRect,
    pub(crate) cached_scrollbar_thumb: FloatRect,
    pub(crate) cached_footer_guide_rect: FloatRect,
    pub(crate) cached_footer_guide_dismiss_rect: FloatRect,
    pub(crate) cached_footer_table_tsv_rect: FloatRect,
    pub(crate) cached_footer_table_md_rect: FloatRect,
    pub(crate) cached_footer_table_csv_rect: FloatRect,
    pub(crate) cached_footer_copy_rect: FloatRect,
    pub(crate) cached_footer_md_rect: FloatRect,
    pub(crate) cached_footer_close_rect: FloatRect,
}

impl Default for OcrResultWindow {
    fn default() -> Self {
        let initial = PixelRect::new(160, 100, 1040, 680);
        Self {
            visible: false,
            maximized: false,
            view_mode: geometry::resolve_preferred_view_mode(),
            inplace_style: OcrInPlaceStyle::Overlay,
            window_rect: initial,
            restore_rect: initial,
            zoom: OcrResultViewMath::DEFAULT_CANVAS_ZOOM,
            pan_x: 0.0,
            pan_y: 0.0,
            dpi_scale: 1.0,
            image: None,
            document: OcrWorkbenchDocument::new(),
            text_pane_original_doc: OcrWorkbenchDocument::new(),
            text_pane_translated_doc: OcrWorkbenchDocument::new(),
            search_query: String::new(),
            replace_pattern: String::new(),
            generation_token: 0,
            hwnd_raw: 0,

            always_on_top: false,
            active_engine: String::new(),
            source_lang_label: "Auto".to_string(),
            target_lang_label: String::new(),
            elapsed_ms: 0,
            merge_paragraphs: false,
            table_preview_mode: false,
            show_find_bar: false,
            find_focus_field: 255,
            find_cursor_char: 0,
            replace_cursor_char: 0,
            find_select_all: false,
            replace_select_all: false,
            find_matches: Vec::new(),
            find_active_idx: 0,

            ocr_lines: Vec::new(),
            ocr_line_boxes: Vec::new(),
            canvas_sel_anchor: None,
            canvas_sel_caret: None,
            selected_canvas_lines: Vec::new(),
            hover_canvas_line: None,
            hover_translated_block: None,
            is_panning_canvas: false,
            space_pan_key_held: false,
            pan_start_pt: (0.0, 0.0),
            pan_start_offset: (0.0, 0.0),
            is_marquee_selecting: false,
            marquee_start: (0.0, 0.0),
            marquee_curr: (0.0, 0.0),

            translate_state: TranslateSessionState::default(),
            showing_translated: false,
            peeking_original: false,
            translate_in_flight: false,

            text_anchor: DocumentTextPos::default(),
            text_caret: DocumentTextPos::default(),
            has_caret: false,
            is_selecting_text: false,
            selected_row_anchor: -1,
            selected_row_end: -1,
            is_selecting_rows: false,
            text_scroll_y: 0.0,
            text_max_scroll: 0.0,
            text_total_height: 0.0,

            ime_composing: false,
            ime_comp_str: String::new(),
            ime_comp_cursor_chars: 0,
            pending_high_surrogate: None,

            hover_header_action: None,
            hover_zoom_btn: OcrZoomBarButton::None,
            hover_sub_action: None,
            hover_line_index: None,
            hover_line_copy_btn: None,
            hover_gutter_row: None,
            hover_scrollbar: false,
            hover_status_badge: false,
            copied_line_index: None,
            copied_feedback_until_ms: 0,
            copied_selection_flag: false,
            copied_word_flag: false,
            copied_succeeded: false,
            transient_notice: String::new(),
            transient_notice_until_ms: 0,
            dragging_scrollbar: false,
            scrollbar_drag_offset: 0.0,

            history_entries: VecDeque::new(),
            active_history_index: 0,
            qr_codes: Vec::new(),
            engine_sources: Vec::new(),
            status_badge: String::new(),
            status_detail: String::new(),
            regex_mode: false,
            roi_selecting: false,
            is_loading_state: false,
            loading_busy: false,
            loading_spin_angle: 0.0,
            vlm_in_flight: false,
            roi_in_flight: false,
            drop_in_flight: false,

            deep_ocr_installed: false,
            deep_ocr_downloading: false,
            deep_ocr_error: false,
            deep_ocr_progress: 0,
            deep_ocr_rerunning: false,
            deep_ocr_dismissed: geometry::resolve_deep_guide_dismissed(),
            deep_ocr_poll_in_flight: false,

            editing_translated_block: None,
            editing_translated_text: String::new(),
            inline_edit_caret: 0,
            inline_edit_select_all: false,

            hover_canvas_bar: None,
            hover_qr_index: None,
            hover_footer_btn: FooterButton::None,
            pressed_target: PressedTarget::None,
            middle_down_pt: None,
            is_char_selecting_canvas: false,
            geometry_initialized: false,
            resize_move_start_rect: initial,

            cached_source_bgra: None,
            cached_header_items: Vec::new(),
            cached_status_badge_rect: FloatRect::default(),
            cached_canvas_bar_items: Vec::new(),
            cached_inline_edit_rect: FloatRect::default(),
            cached_sub_items: Vec::new(),
            cached_sub_bar_height: workbench_pane::SUB_BAR_HEIGHT_BASE,
            cached_find_bar_height: 0.0,
            cached_block_copy_rects: Vec::new(),
            cached_row_rects: Vec::new(),
            cached_row_metrics: Vec::new(),
            cached_find_rect: FloatRect::default(),
            cached_replace_rect: FloatRect::default(),
            cached_scrollbar_track: FloatRect::default(),
            cached_scrollbar_thumb: FloatRect::default(),
            cached_footer_guide_rect: FloatRect::default(),
            cached_footer_guide_dismiss_rect: FloatRect::default(),
            cached_footer_table_tsv_rect: FloatRect::default(),
            cached_footer_table_md_rect: FloatRect::default(),
            cached_footer_table_csv_rect: FloatRect::default(),
            cached_footer_copy_rect: FloatRect::default(),
            cached_footer_md_rect: FloatRect::default(),
            cached_footer_close_rect: FloatRect::default(),
        }
    }
}

impl OcrResultWindow {
    /// 载入新一轮截图与识别结果并打开对比工作台（更新代数令牌防旧异步回调幽灵重弹）。
    pub fn open_with_extraction(&mut self, image: OcrImage, page: OcrPageExtraction) -> u64 {
        self.open_with_extraction_extras(image, page, OcrExtractionExtras::default())
    }

    /// 载入含扩展载荷（`qrCodes`/`engineSources`/`statusBadge`/`statusDetail`/`initialTranslation`/`translatedImage`/`autoOpenTranslated`）的 OCR 结果。
    pub fn open_with_extraction_extras(
        &mut self,
        image: OcrImage,
        page: OcrPageExtraction,
        extras: OcrExtractionExtras,
    ) -> u64 {
        self.load_extraction_internal(image, page, extras, true)
    }

    pub(crate) fn load_extraction_internal(
        &mut self,
        image: OcrImage,
        page: OcrPageExtraction,
        extras: OcrExtractionExtras,
        record_history: bool,
    ) -> u64 {
        if !cfg!(test) && crate::ipc_dispatch::is_off_main_ui_thread() {
            let next_tok = self.generation_token.wrapping_add(1);
            crate::ipc_dispatch::push_ui_command(
                crate::ipc_dispatch::OverlayUiCommand::OcrOpenDirect {
                    image: Box::new(image),
                    page: Box::new(page),
                    extras: Box::new(extras),
                    record_history,
                },
            );
            return next_tok;
        }
        self.generation_token = self.generation_token.wrapping_add(1);
        prune_pending_translate_before(self.generation_token);
        let raw_text = page
            .lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let default_lb_mode = geometry::resolve_configured_line_break_mode();
        self.ocr_lines = page.lines.clone();
        self.ocr_line_boxes = canvas_view::build_ocr_line_boxes(&self.ocr_lines);
        self.document.load(
            page.lines,
            raw_text,
            OcrTextSource::Body,
            default_lb_mode,
            self.merge_paragraphs,
        );
        self.text_pane_original_doc.clear();
        self.text_pane_translated_doc.clear();

        self.active_engine = if page.active_engine.trim().is_empty() {
            "windows_ocr".to_string()
        } else {
            page.active_engine
        };
        if self.active_engine != "windows_ocr" && !self.active_engine.is_empty() {
            self.deep_ocr_installed = true;
        }
        self.elapsed_ms = page.elapsed_ms;
        self.qr_codes = extras.qr_codes;
        self.engine_sources = extras.engine_sources;
        self.status_badge = extras.status_badge;
        self.status_detail = extras.status_detail;
        self.source_lang_label = self
            .ocr_line_boxes
            .first()
            .map(|b| b.detected_lang.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Auto".to_string());
        self.target_lang_label = OverlayI18n::global().dwrite_locale().to_string();

        self.cached_source_bgra = ocr_image_to_bgra_buf(&image);
        self.image = Some(image);

        // 首次打开时按几何策略应用自适应尺寸与跨屏记忆位置（测试中保留默认矩形供断言）
        if !self.geometry_initialized && !cfg!(test) {
            self.view_mode = geometry::resolve_preferred_view_mode();
            let (work, _) = geometry::query_monitor_work_and_device(HWND(self.hwnd_raw as *mut c_void));
            let rect = geometry::compute_adaptive_initial_rect(self, work, None);
            self.window_rect = rect;
            self.restore_rect = rect;
            self.resize_move_start_rect = rect;
            self.geometry_initialized = true;
        }

        self.zoom = OcrResultViewMath::DEFAULT_CANVAS_ZOOM;
        self.pan_x = 0.0;
        self.pan_y = 0.0;
        self.visible = true;
        self.is_loading_state = false;
        self.loading_busy = false;
        self.vlm_in_flight = false;
        self.roi_in_flight = false;
        self.drop_in_flight = false;
        self.deep_ocr_rerunning = false;
        self.roi_selecting = false;
        self.editing_translated_block = None;
        self.editing_translated_text.clear();
        self.inline_edit_caret = 0;
        self.inline_edit_select_all = false;
        self.pressed_target = PressedTarget::None;

        self.translate_state = TranslateSessionState::default();
        self.showing_translated = false;
        self.peeking_original = false;
        self.translate_in_flight = false;

        let initial_tr_img = extras::decode_translated_image_from_extras(
            &extras.translated_image_path,
            &extras.translated_image_base64,
        );
        if !extras.initial_translation.is_empty() || initial_tr_img.is_some() {
            let joined = extras.initial_translation.join("\n");
            self.translate_state.line_boxes = self.ocr_line_boxes.clone();
            self.translate_state.translated_lines = extras.initial_translation;
            self.translate_state.rendered_translated = initial_tr_img.or_else(|| {
                if extras.auto_open_translated {
                    extras::synthesize_translated_image_from_lines(
                        self.cached_source_bgra.as_ref()?,
                        &self.ocr_line_boxes,
                        &self.translate_state.translated_lines,
                    )
                } else {
                    None
                }
            });
            self.document.translation_pane.translated_text = joined;
            self.document.translation_pane.original_snapshot =
                self.document.text_utf8().to_string();
            if extras.auto_open_translated {
                self.showing_translated = true;
                self.has_caret = false;
            }
        }
        self.table_preview_mode = false;
        self.canvas_sel_anchor = None;
        self.canvas_sel_caret = None;
        self.selected_canvas_lines.clear();
        self.hover_canvas_line = None;
        self.hover_translated_block = None;
        self.hover_qr_index = None;
        self.is_char_selecting_canvas = false;
        self.text_anchor = DocumentTextPos::default();
        self.text_caret = DocumentTextPos::default();
        self.has_caret = false;
        self.selected_row_anchor = -1;
        self.selected_row_end = -1;
        self.text_scroll_y = 0.0;
        self.hover_line_index = None;
        self.hover_line_copy_btn = None;
        self.hover_gutter_row = None;
        self.copied_line_index = None;
        self.copied_feedback_until_ms = 0;
        self.transient_notice.clear();
        self.transient_notice_until_ms = 0;
        workbench_pane::recompute_find_matches(self);
        rpc_actions::sync_loading_anim_timer(self);

        if record_history {
            extras::push_history_snapshot(self);
        }

        let font_min_px = OverlayThemeHub::global().scaled_font_px(12.0);
        let _ = self.render_workbench_window();
        t3k_info!(
            "OCR 工作台打开: gen={}, mode={:?}, qr={}, font_min_px={:.1}",
            self.generation_token,
            self.view_mode,
            self.qr_codes.len(),
            font_min_px
        );
        self.generation_token
    }

    /// 供 P1 `ocr.selectResultRange` RPC 联动选中工作台文本区间并滚入视口。
    pub fn select_result_range(
        &mut self,
        start_line: usize,
        start_col: usize,
        end_line: usize,
        end_col: usize,
    ) {
        let rows = self.document.rows();
        if rows.is_empty() {
            return;
        }
        let s_row = start_line.min(rows.len() - 1);
        let e_row = end_line.min(rows.len() - 1);
        let s_col = start_col.min(rows[s_row].text.chars().count());
        let e_col = end_col.min(rows[e_row].text.chars().count());
        self.text_anchor = DocumentTextPos::new(s_row as i32, s_col);
        self.text_caret = DocumentTextPos::new(e_row as i32, e_col);
        self.has_caret = true;
        self.selected_row_anchor = -1;
        self.selected_row_end = -1;
        workbench_pane::scroll_caret_into_view(self);
        if self.visible {
            let _ = self.render_workbench_window();
        }
    }

    /// 上下文感知顶栏翻译入口：`Text` 视图或无原图走纯文本就地翻译，其余走原位图译。
    pub fn trigger_top_bar_translate(&mut self) {
        if self.view_mode == OcrViewMode::Text || self.cached_source_bgra.is_none() {
            extras::toggle_text_pane_translation(self);
        } else {
            self.trigger_translate();
        }
    }

    pub fn render_workbench_window(&mut self) -> Result<(), String> {
        let res = render::render_live_window(self);
        if let Err(ref err) = res {
            t3k_warn!("OCR 工作台渲染失败: {err}");
        }
        res
    }

    pub fn set_view_mode(&mut self, mode: OcrViewMode) {
        if self.view_mode != mode {
            self.view_mode = mode;
            // 1:1 对齐 main：切 Tab 复位画布缩放平移，并在切入 Split 时温和微扩窄窗
            self.zoom = OcrResultViewMath::DEFAULT_CANVAS_ZOOM;
            self.pan_x = 0.0;
            self.pan_y = 0.0;
            geometry::apply_tab_switch_geometry(self, mode);
            geometry::persist_view_mode_preference(mode);
        }
        if self.visible {
            let _ = self.render_workbench_window();
        }
    }

    pub fn set_inplace_style(&mut self, style: OcrInPlaceStyle) {
        self.inplace_style = style;
        if self.visible {
            let _ = self.render_workbench_window();
        }
    }

    pub fn apply_search_replace(&mut self, query: &str, replacement: &str) -> usize {
        self.search_query = query.to_string();
        self.replace_pattern = replacement.to_string();
        self.find_cursor_char = self.search_query.chars().count();
        self.replace_cursor_char = self.replace_pattern.chars().count();
        let trimmed = self.search_query.trim();
        if trimmed.is_empty() {
            self.find_matches.clear();
            return 0;
        }
        if self.regex_mode
            && let Ok(found) = self.document.find_regex_matches(trimmed, true)
        {
            let count = found.len();
            let ci_pat = if trimmed.starts_with("(?") {
                trimmed.to_string()
            } else {
                format!("(?i){trimmed}")
            };
            let (changed, regex_valid) =
                self.document.regex_replace(&ci_pat, &self.replace_pattern);
            if regex_valid {
                workbench_pane::recompute_find_matches(self);
                if changed && self.visible {
                    let _ = self.render_workbench_window();
                }
                return count;
            }
        }
        let count = workbench_pane::count_literal_matches_in_doc(&self.document, trimmed);
        let escaped_pat = escape_ci_literal_regex(trimmed);
        let escaped_rep = escape_regex_replacement_literal(&self.replace_pattern);
        let (mut changed, _) = self.document.regex_replace(&escaped_pat, &escaped_rep);
        if !changed && count > 0 {
            let mut spans = Vec::new();
            for (r_idx, row) in self.document.rows().iter().enumerate() {
                for (b0, b1) in workbench_pane::find_literal_matches_in_str(&row.text, trimmed) {
                    spans.push((r_idx, b0, b1));
                }
            }
            for (r_idx, b0, b1) in spans.into_iter().rev() {
                if let Some(row) = self.document.rows().get(r_idx) {
                    let c0 = workbench_pane::byte_to_char_idx(&row.text, b0);
                    let c1 = workbench_pane::byte_to_char_idx(&row.text, b1);
                    let out = self.document.insert_text(
                        DocumentTextPos::new(r_idx as i32, c0),
                        DocumentTextPos::new(r_idx as i32, c1),
                        &self.replace_pattern,
                    );
                    if out.changed {
                        changed = true;
                    }
                }
            }
        }
        workbench_pane::recompute_find_matches(self);
        if changed && self.visible {
            let _ = self.render_workbench_window();
        }
        count
    }

    pub fn chrome_buttons_layout(&self) -> WindowChromeButtonsLayout {
        let header_h = HEADER_HEIGHT_BASE * self.dpi_scale.max(1.0);
        OcrResultViewMath::compute_window_chrome_buttons(
            self.window_rect.width as f32,
            0.0,
            header_h,
            self.dpi_scale,
        )
    }

    pub fn handle_chrome_button(
        &mut self,
        x: f32,
        y: f32,
        work_area: PixelRect,
    ) -> WindowChromeButton {
        let btn = self.chrome_buttons_layout().hit_test(x, y);
        match btn {
            WindowChromeButton::MaximizeRestore => self.toggle_maximize_restore(work_area),
            WindowChromeButton::Minimize => self.minimize_window(),
            WindowChromeButton::Close => self.close(),
            WindowChromeButton::None => {}
        }
        btn
    }

    pub fn toggle_maximize_restore(&mut self, work_area: PixelRect) {
        if self.maximized {
            self.maximized = false;
            self.window_rect = OcrResultViewMath::compute_restored_window_rect(
                self.restore_rect,
                work_area,
                MIN_WINDOW_W_DIP,
                MIN_WINDOW_H_DIP,
                1040,
                680,
            );
            if !cfg!(test) && self.hwnd_raw != 0 {
                let hwnd = HWND(self.hwnd_raw as *mut c_void);
                if unsafe { IsWindow(Some(hwnd)).as_bool() } {
                    unsafe {
                        let _ = ShowWindow(hwnd, SW_RESTORE);
                    }
                    let radius = (10.0 * self.dpi_scale.max(1.0)).round() as i32;
                    let _ = apply_overlay_rounded_corners(
                        hwnd,
                        self.window_rect.width,
                        self.window_rect.height,
                        radius,
                    );
                }
            }
        } else {
            self.restore_rect = self.window_rect;
            self.maximized = true;
            self.window_rect = OcrResultViewMath::compute_maximized_work_area_rect(
                work_area,
                MIN_WINDOW_W_DIP,
                MIN_WINDOW_H_DIP,
            );
            if !cfg!(test) && self.hwnd_raw != 0 {
                let hwnd = HWND(self.hwnd_raw as *mut c_void);
                if unsafe { IsWindow(Some(hwnd)).as_bool() } {
                    unsafe {
                        let _ = ShowWindow(hwnd, SW_MAXIMIZE);
                    }
                    let _ = apply_overlay_rounded_corners(
                        hwnd,
                        self.window_rect.width,
                        self.window_rect.height,
                        0,
                    );
                }
            }
        }
        if self.visible {
            let _ = self.render_workbench_window();
        }
    }

    pub fn minimize_window(&mut self) {
        if !cfg!(test) && self.hwnd_raw != 0 {
            let hwnd = HWND(self.hwnd_raw as *mut c_void);
            if unsafe { IsWindow(Some(hwnd)).as_bool() } {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_MINIMIZE);
                }
            }
        }
    }

    pub fn toggle_always_on_top(&mut self) {
        self.always_on_top = !self.always_on_top;
        if !cfg!(test) && self.hwnd_raw != 0 {
            let hwnd = HWND(self.hwnd_raw as *mut c_void);
            if unsafe { IsWindow(Some(hwnd)).as_bool() } {
                let z = if self.always_on_top {
                    HWND_TOPMOST
                } else {
                    HWND_NOTOPMOST
                };
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        Some(z),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
        }
        let i18n = OverlayI18n::global();
        let notice = if self.always_on_top {
            i18n.tr("窗口已置顶", "Window pinned on top")
        } else {
            i18n.tr("已取消窗口置顶", "Window unpinned")
        };
        self.set_transient_notice(notice, 1600);
        if self.visible {
            let _ = self.render_workbench_window();
        }
    }

    pub fn toggle_merge_paragraphs(&mut self) {
        self.merge_paragraphs = !self.merge_paragraphs;
        let _ = self.document.set_merge_paragraphs(self.merge_paragraphs);
        self.text_scroll_y = 0.0;
        self.has_caret = false;
        workbench_pane::recompute_find_matches(self);
        if self.visible {
            let _ = self.render_workbench_window();
        }
    }

    pub fn toggle_table_preview(&mut self) {
        if self.document.has_table() {
            self.table_preview_mode = !self.table_preview_mode;
            if self.table_preview_mode && self.view_mode == OcrViewMode::InPlace {
                self.set_view_mode(OcrViewMode::Split);
                return;
            }
            if self.visible {
                let _ = self.render_workbench_window();
            }
        }
    }

    pub fn canvas_pane_rect(&self) -> FloatRect {
        canvas_view::canvas_pane_rect(self)
    }

    pub fn current_canvas_metrics(&self) -> OcrCanvasImageMetrics {
        canvas_view::current_canvas_metrics(self)
    }

    /// 以鼠标指针为锚点进行无级滚轮缩放（严格使用扣除 30px 上下文条的 `img_vp` 与 DPI 缩放 `bottom_clearance`）。
    pub fn zoom_at_cursor(&mut self, anchor_x: f32, anchor_y: f32, wheel_delta: i32) {
        let Some(ref img) = self.image else {
            return;
        };
        let s = OcrResultViewMath::safe_scale(self.dpi_scale);
        let img_vp = canvas_view::canvas_image_viewport_for_pane(self, self.canvas_pane_rect());
        let bottom_clear = canvas_view::canvas_bottom_clearance(s);
        let old_zoom = self.zoom;
        let new_zoom = OcrResultViewMath::step_wheel_zoom(old_zoom, wheel_delta);
        let new_pan = OcrResultViewMath::compute_centered_zoom_pan(
            img_vp,
            img.width as i32,
            img.height as i32,
            old_zoom,
            new_zoom,
            self.pan_x,
            self.pan_y,
            anchor_x,
            anchor_y,
            s,
            bottom_clear,
        );
        self.zoom = new_zoom;
        self.pan_x = new_pan.x;
        self.pan_y = new_pan.y;
        if self.visible {
            let _ = self.render_workbench_window();
        }
    }

    pub fn zoom_bar_layout(&self) -> OcrCanvasZoomBarLayout {
        canvas_view::zoom_bar_layout(self)
    }

    /// 设置暂态提示并挂载 `TIMER_COPY_FEEDBACK_ID` 确保到期自动消退重绘（杜绝提示永久卡留）。
    pub fn set_transient_notice(&mut self, msg: impl Into<String>, duration_ms: u64) {
        self.transient_notice = msg.into();
        self.transient_notice_until_ms = now_epoch_ms().saturating_add(duration_ms);
        self.arm_feedback_timer(duration_ms);
    }

    pub(crate) fn arm_feedback_timer(&self, duration_ms: u64) {
        if !cfg!(test) && self.hwnd_raw != 0 && duration_ms > 0 {
            let elapse = duration_ms.clamp(200, 35_000) as u32;
            unsafe {
                let _ = SetTimer(
                    Some(HWND(self.hwnd_raw as *mut c_void)),
                    TIMER_COPY_FEEDBACK_ID,
                    elapse,
                    None,
                );
            }
        }
    }

    /// 当前是否处于文本输入焦点态（用于 `Space` 窥视、快捷键与 IME 隔离判定）。
    #[inline]
    pub fn is_text_input_active(&self) -> bool {
        self.has_caret
            || (self.show_find_bar && self.find_focus_field <= 1)
            || self.editing_translated_block.is_some()
    }

    #[inline]
    pub fn has_char_selection(&self) -> bool {
        self.has_caret && self.text_anchor != self.text_caret
    }

    #[inline]
    pub fn has_row_selection(&self) -> bool {
        self.selected_row_anchor >= 0 && self.selected_row_end >= 0
    }

    #[inline]
    pub fn has_canvas_char_selection(&self) -> bool {
        matches!(
            (self.canvas_sel_anchor, self.canvas_sel_caret),
            (Some(a), Some(c)) if a != c
        )
    }

    #[inline]
    pub fn has_any_selection_for_copy(&self) -> bool {
        self.has_char_selection()
            || self.has_row_selection()
            || ((self.view_mode == OcrViewMode::InPlace
                || (self.view_mode == OcrViewMode::Split && !self.showing_translated))
                && (self.has_canvas_char_selection() || !self.selected_canvas_lines.is_empty()))
    }

    pub fn copy_all_or_selection(&mut self) -> bool {
        let i18n = OverlayI18n::global();
        let had_sel = self.has_any_selection_for_copy();
        let text = self.resolve_effective_copy_text();
        if text.is_empty() {
            self.set_transient_notice(i18n.tr("未识别到文字", "No text recognized"), 1600);
            return false;
        }
        let ok = write_unicode_text_to_clipboard(&text);
        self.copied_succeeded = ok;
        self.copied_line_index = None;
        self.copied_selection_flag = had_sel;
        self.copied_word_flag = false;
        if ok {
            self.copied_feedback_until_ms = now_epoch_ms().saturating_add(1600);
            self.arm_feedback_timer(1650);
        }
        let msg = if ok {
            if had_sel {
                i18n.tr("已复制选区", "Selection copied")
            } else {
                i18n.tr("已复制到剪贴板", "Copied")
            }
        } else {
            i18n.tr("复制失败", "Copy failed")
        };
        self.set_transient_notice(msg, 1600);
        if self.visible {
            let _ = self.render_workbench_window();
        }
        ok
    }

    pub fn resolve_effective_copy_text(&self) -> String {
        if self.view_mode == OcrViewMode::InPlace && self.showing_translated {
            let joined = self.translate_state.translated_lines.join("\n");
            if !joined.trim().is_empty() {
                return joined;
            }
        }
        let canvas_sel = canvas_view::selected_canvas_text(self);
        if !canvas_sel.is_empty()
            && (self.view_mode == OcrViewMode::InPlace
                || (self.view_mode == OcrViewMode::Split && !self.has_text_selection()))
        {
            return canvas_sel;
        }
        let text_sel = workbench_pane::selected_text_or_rows_utf8(self);
        if !text_sel.is_empty() {
            return text_sel;
        }
        if self.document.translation_pane.showing_translated {
            return self.document.text_utf8().to_string();
        }
        if self.showing_translated
            && !self.document.translation_pane.translated_text.is_empty()
        {
            return self.document.translation_pane.translated_text.clone();
        }
        self.document.text_utf8().to_string()
    }

    #[inline]
    pub fn has_text_selection(&self) -> bool {
        self.has_char_selection() || self.has_row_selection()
    }

    /// 0ms 升格当前图像（或 `Text` 模式桌面文字贴图卡片）为常驻桌面贴图。
    pub fn promote_to_pin(&mut self) -> bool {
        if self.view_mode == OcrViewMode::Text || self.cached_source_bgra.is_none() {
            return extras::promote_text_card_to_pin(self);
        }
        let active = self.active_canvas_image_buf().cloned();
        let Some(buf) = active else {
            return extras::promote_text_card_to_pin(self);
        };
        let w = buf.width().max(1);
        let h = buf.height().max(1);
        let pin_id = (self.window_rect.x as u64 & 0xFFFF)
            .wrapping_mul(1_000_003)
            .wrapping_add(self.generation_token)
            .max(1);
        let entry = RestoredPinEntry {
            record: LedgerPinRecord {
                pin_id,
                rect: LedgerRectDto {
                    x: self.window_rect.x + 24,
                    y: self.window_rect.y + 48,
                    width: w as i32,
                    height: h as i32,
                },
                dpi: (96.0 * self.dpi_scale.max(1.0)).round() as u32,
                opacity: 1.0,
                zoom_scale: 1.0,
                collapsed: false,
                locked: false,
                click_through: false,
                group_id: String::new(),
                note_text: if self.showing_translated {
                    self.translate_state.translated_lines.join(" ")
                } else {
                    String::new()
                },
                shm_mapping_name: String::new(),
                sidecar_key: String::new(),
                width: w,
                height: h,
                stride: w * 4,
                color_profile_crc: 0,
                ..Default::default()
            },
            image: buf,
            no_activate: true,
        };
        apply_restored_pins_from_ledger(&[entry]);
        self.close();
        true
    }

    pub fn active_canvas_image_buf(&self) -> Option<&ImageBuf> {
        if self.showing_translated && !self.peeking_original {
            if let Some(ref tr) = self.translate_state.rendered_translated {
                return Some(tr);
            }
        }
        self.cached_source_bgra.as_ref()
    }

    /// 触发或切换 P1 RPC `"overlay.translateBatch"` 原位批量翻译（携带 `generation_token` 防过期覆盖）。
    pub fn trigger_translate(&mut self) {
        let i18n = OverlayI18n::global();
        if self.showing_translated {
            self.showing_translated = false;
            self.peeking_original = false;
            self.editing_translated_block = None;
            self.editing_translated_text.clear();
            self.set_transient_notice(
                i18n.tr("原图对照 (Tab 切译图)", "Original (Tab: Translated)"),
                1800,
            );
            if self.visible {
                let _ = self.render_workbench_window();
            }
            return;
        }
        if !self.translate_state.translated_lines.is_empty()
            || self.translate_state.rendered_translated.is_some()
        {
            self.showing_translated = true;
            self.peeking_original = false;
            // 进入译图态清理正文光标，确保按住 Space 立即窥视原图而非误插空格
            self.has_caret = false;
            self.set_transient_notice(
                i18n.tr("译图模式 (Tab 切原图 · Space 窥视)", "Translated (Tab: Original · Space: Peek)"),
                2000,
            );
            if self.visible {
                let _ = self.render_workbench_window();
            }
            return;
        }
        if self.translate_in_flight {
            return;
        }
        let Some(img) = self.cached_source_bgra.clone() else {
            return;
        };
        if self.ocr_line_boxes.is_empty() {
            self.set_transient_notice(i18n.tr("无可翻译文字", "No text to translate"), 1600);
            return;
        }
        if !OverlayIpcClient::global().has_pipe_session() {
            self.set_transient_notice(
                i18n.tr("翻译失败，请稍后重试", "Translation failed"),
                2000,
            );
            if self.visible {
                let _ = self.render_workbench_window();
            }
            return;
        }

        let token = self.generation_token;
        let boxes = self.ocr_line_boxes.clone();
        let target_lang = i18n.dwrite_locale().to_string();
        let hwnd_raw = self.hwnd_raw;
        let cur_doc_text = self.document.text_utf8().to_string();
        let req_id = self
            .document
            .translation_pane
            .begin_request(cur_doc_text);
        self.translate_in_flight = true;
        self.has_caret = false;
        rpc_actions::sync_loading_anim_timer(self);
        self.set_transient_notice(i18n.tr("正在原位翻译...", "Translating..."), 15_000);
        if self.visible {
            let _ = self.render_workbench_window();
        }

        let _ = std::thread::Builder::new()
            .name("t3k-ocr-wb-tr".to_string())
            .spawn(move || {
                let res = run_inplace_translate_with_boxes(&img, boxes, &target_lang, None);
                store_pending_translate_result(token, req_id, res);
                if hwnd_raw != 0 {
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(hwnd_raw as *mut c_void)),
                            WM_APP_OCR_TRANSLATE_DONE,
                            WPARAM(req_id as usize),
                            LPARAM(token as isize),
                        );
                    }
                }
            });
    }

    pub fn consume_pending_translate_result(&mut self, req_id: u64) {
        self.consume_pending_translate_result_with_token(req_id, None);
    }

    pub fn consume_pending_translate_result_with_token(
        &mut self,
        req_id: u64,
        posted_token: Option<u64>,
    ) {
        if let Some(tok) = posted_token
            && tok != self.generation_token
        {
            if let Ok(mut map) = pending_translate_map().lock() {
                map.remove(&(tok, req_id));
                map.retain(|&(t, _), _| t >= self.generation_token);
            }
            return;
        }
        let Some(res) = take_pending_translate_result(self.generation_token, req_id) else {
            return;
        };
        if !self.visible {
            return;
        }
        if req_id != self.document.translation_pane.request_id {
            return;
        }
        self.translate_in_flight = false;
        rpc_actions::sync_loading_anim_timer(self);
        let i18n = OverlayI18n::global();
        match res {
            Ok(state) => {
                let joined = state.translated_lines.join("\n");
                if !state.source_lang.trim().is_empty() {
                    self.source_lang_label = state.source_lang.clone();
                }
                if !state.target_lang.trim().is_empty() {
                    self.target_lang_label = state.target_lang.clone();
                }
                let _ = self.document.translation_pane.complete_request(
                    req_id,
                    joined,
                    self.target_lang_label.clone(),
                );
                // 原位图译保持右侧文本默认仍显示原文（可通过次级条「译文」胶囊 0ms 复用译文切换）
                self.document.translation_pane.showing_translated = false;
                self.translate_state = state;
                self.showing_translated = true;
                self.peeking_original = false;
                self.has_caret = false;
                // 同步回写到当前活动历史快照
                if let Some(entry) = self.history_entries.get_mut(self.active_history_index) {
                    entry.translated_lines = self.translate_state.translated_lines.clone();
                }
                self.set_transient_notice(
                    i18n.tr("译图模式 (Tab 切原图 · Space 窥视)", "Translated (Tab: Original · Space: Peek)"),
                    2200,
                );
            }
            Err(err) => {
                let _ = self.document.translation_pane.fail_request(req_id);
                t3k_warn!("OCR 工作台原位翻译失败: {err}");
                self.set_transient_notice(
                    i18n.tr("翻译失败，请稍后重试", "Translation failed"),
                    2400,
                );
            }
        }
        let _ = self.render_workbench_window();
    }

    pub fn export_markdown_via_worker(&mut self) {
        clipboard_export::export_document_via_worker(self);
    }

    pub fn build_markdown_export_string(&self) -> String {
        let table = self.document.effective_table();
        if self.table_preview_mode && table.is_table {
            return table.to_markdown();
        }
        let body = self.document.text_utf8();
        if self.showing_translated && !self.translate_state.translated_lines.is_empty() {
            let mut out = String::new();
            for (idx, line) in self.ocr_lines.iter().enumerate() {
                if !out.is_empty() {
                    out.push_str("\n\n");
                }
                out.push_str(&line.text);
                if let Some(tr) = self.translate_state.translated_lines.get(idx)
                    && !tr.trim().is_empty()
                {
                    out.push_str("\n> ");
                    out.push_str(tr.trim());
                }
            }
            if !out.is_empty() {
                return out;
            }
        }
        body.to_string()
    }

    pub fn export_csv_via_worker(&mut self) {
        clipboard_export::export_csv_via_worker(self);
    }

    pub fn close(&mut self) {
        self.generation_token = self.generation_token.wrapping_add(1);
        prune_pending_translate_before(self.generation_token);
        self.translate_in_flight = false;
        self.vlm_in_flight = false;
        self.roi_in_flight = false;
        self.drop_in_flight = false;
        self.deep_ocr_rerunning = false;
        self.loading_busy = false;
        self.is_loading_state = false;
        self.peeking_original = false;
        self.space_pan_key_held = false;
        self.pressed_target = PressedTarget::None;
        self.visible = false;
        if self.hwnd_raw != 0 {
            let hwnd = HWND(self.hwnd_raw as *mut c_void);
            if !cfg!(test) {
                unsafe {
                    let _ = KillTimer(Some(hwnd), TIMER_COPY_FEEDBACK_ID);
                    let _ = KillTimer(Some(hwnd), TIMER_LOADING_ANIM_ID);
                    let _ = KillTimer(Some(hwnd), TIMER_DEEP_OCR_POLL_ID);
                }
            }
            render::release_surface_for_hwnd(hwnd);
            hide_native_window("ocr_result_window", self.hwnd_raw);
        }
    }

    pub fn bounding_rect_i(&self) -> RectI {
        RectI::new(
            self.window_rect.x,
            self.window_rect.y,
            self.window_rect.right(),
            self.window_rect.bottom(),
        )
    }

    #[inline]
    pub fn is_window_zoomed_or_maximized(&self) -> bool {
        if !cfg!(test) && self.hwnd_raw != 0 {
            let hwnd = HWND(self.hwnd_raw as *mut c_void);
            if unsafe { IsWindow(Some(hwnd)).as_bool() } {
                return unsafe { IsZoomed(hwnd).as_bool() } || self.maximized;
            }
        }
        self.maximized
    }
}

pub fn ocr_image_to_bgra_buf(image: &OcrImage) -> Option<ImageBuf> {
    let bgra = image.to_bgra8();
    let mut out =
        ImageBuf::new_zeroed(bgra.width.max(1), bgra.height.max(1), PixelFormat::Bgra8Straight)?;
    let n = out.as_bytes().len().min(bgra.data.len());
    out.as_bytes_mut()[..n].copy_from_slice(&bgra.data[..n]);
    Some(out)
}

/// M4 `--snapshot-phase3` 专用离屏 D2D 渲染导出入口（与实机 `HwndRenderSurface` 共用同一套管线）。
pub fn render_ocr_workbench_snapshot_to_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    rect: RectF,
    win: &mut OcrResultWindow,
    palette: &ThemePalette,
) {
    render::render_ocr_workbench_snapshot_to_d2d_impl(gfx, rt, rect, win, palette);
}

static OCR_WORKBENCH: OnceLock<Mutex<OcrResultWindow>> = OnceLock::new();

pub fn global_ocr_result_window() -> &'static Mutex<OcrResultWindow> {
    OCR_WORKBENCH.get_or_init(|| Mutex::new(OcrResultWindow::default()))
}

pub(crate) fn next_generation_guard() -> u64 {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    SEQ.fetch_add(1, Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_ocr::types::OcrPixelFormat;

    #[test]
    fn three_views_zoom_500_percent_and_work_area_maximize_work() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let mut win = OcrResultWindow::default();
        let img = OcrImage {
            width: 800,
            height: 600,
            format: OcrPixelFormat::Bgra8,
            data: vec![255; 800 * 600 * 4],
        };
        let page = OcrPageExtraction {
            lines: vec![OcrResult {
                text: "Tools3000 OCR Test".to_string(),
                box_rect: PixelRect::new(20, 20, 220, 28),
                ..Default::default()
            }],
            active_engine: "windows_ocr".to_string(),
            elapsed_ms: 14,
            ..Default::default()
        };
        let gen1 = win.open_with_extraction(img, page);
        assert!(win.visible && gen1 >= 1);
        assert_eq!(win.ocr_line_boxes.len(), 1);
        assert_eq!(
            win.ocr_line_boxes[0].char_boxes.len(),
            "Tools3000 OCR Test".chars().count()
        );

        win.set_view_mode(OcrViewMode::InPlace);
        assert!(win.canvas_pane_rect().width() > 900.0);

        for _ in 0..16 {
            win.zoom_at_cursor(400.0, 300.0, 120);
        }
        assert_eq!(OcrResultViewMath::zoom_percent(win.zoom), 500);

        let work = PixelRect::new(0, 0, 1920, 1040);
        let btns = win.chrome_buttons_layout();
        let hit = win.handle_chrome_button(
            (btns.maximize_rect.left + btns.maximize_rect.right) * 0.5,
            (btns.maximize_rect.top + btns.maximize_rect.bottom) * 0.5,
            work,
        );
        assert_eq!(hit, WindowChromeButton::MaximizeRestore);
        assert!(win.maximized);
        assert_eq!(win.window_rect, work);

        let prev_gen = win.generation_token;
        win.close();
        assert!(win.generation_token > prev_gen);
        assert!(!win.visible);
        crate::native_win::destroy_native_window("ocr_result_window", &mut win.hwnd_raw);
    }

    #[test]
    fn find_replace_table_csv_and_offscreen_d2d_snapshot_work() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let mut win = OcrResultWindow::default();
        win.view_mode = OcrViewMode::Split;
        let img = OcrImage {
            width: 640,
            height: 400,
            format: OcrPixelFormat::Bgra8,
            data: vec![242; 640 * 400 * 4],
        };
        let page = OcrPageExtraction {
            lines: vec![
                OcrResult::new("Item", 0.99, PixelRect::new(20, 20, 80, 24)),
                OcrResult::new("Price", 0.99, PixelRect::new(180, 20, 80, 24)),
                OcrResult::new("Apple", 0.99, PixelRect::new(20, 60, 80, 24)),
                OcrResult::new("10.0", 0.99, PixelRect::new(180, 60, 80, 24)),
            ],
            active_engine: "ppocr_v6_medium".to_string(),
            elapsed_ms: 28,
            ..Default::default()
        };
        win.open_with_extraction(img, page);
        assert!(win.document.has_table());
        let csv = win.document.effective_table().to_csv(true);
        assert!(csv.starts_with('\u{FEFF}'));
        assert!(csv.contains("Item,Price"));

        let replaced = win.apply_search_replace("Apple", "Orange");
        assert_eq!(replaced, 1);
        assert!(win.document.text_utf8().contains("Orange"));
        // 验证编辑同步到表格 CSV
        assert!(win.document.effective_table().to_csv(true).contains("Orange,10.0"));

        let gfx = SharedGraphics::new().expect("SharedGraphics::new");
        let dc_rt = gfx.create_dc_target().expect("create_dc_target");
        let pal = OverlayThemeHub::global().current_palette();
        unsafe {
            use windows::Win32::Foundation::RECT;
            use windows::Win32::Graphics::Gdi::{
                BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection,
                DIB_RGB_COLORS, DeleteDC, DeleteObject, SelectObject,
            };
            use windows::core::Interface;

            let mem_dc = CreateCompatibleDC(None);
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: 1160,
                    biHeight: -740,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let dib = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                .expect("CreateDIBSection");
            let old = SelectObject(mem_dc, dib.into());
            let rc = RECT {
                left: 0,
                top: 0,
                right: 1160,
                bottom: 740,
            };
            dc_rt.BindDC(mem_dc, &rc).expect("BindDC");
            let rt: ID2D1RenderTarget = dc_rt.cast().expect("cast rt");
            rt.BeginDraw();
            render_ocr_workbench_snapshot_to_d2d(
                &gfx,
                &rt,
                RectF::new(0.0, 0.0, 1160.0, 740.0),
                &mut win,
                &pal,
            );
            rt.EndDraw(None, None).expect("EndDraw");
            let _ = SelectObject(mem_dc, old);
            let _ = DeleteObject(dib.into());
            let _ = DeleteDC(mem_dc);
        }
        win.close();
        crate::native_win::destroy_native_window("ocr_result_window", &mut win.hwnd_raw);
    }

    #[test]
    fn generation_token_map_isolates_concurrent_translation_results() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let mut win = OcrResultWindow::default();
        let img = OcrImage {
            width: 320,
            height: 200,
            format: OcrPixelFormat::Bgra8,
            data: vec![245; 320 * 200 * 4],
        };
        let page1 = OcrPageExtraction {
            lines: vec![OcrResult::new("First session", 0.99, PixelRect::new(10, 10, 120, 22))],
            ..Default::default()
        };
        let gen1 = win.open_with_extraction(img.clone(), page1);
        let req1 = win
            .document
            .translation_pane
            .begin_request(win.document.text_utf8().to_string());
        win.translate_in_flight = true;

        let page2 = OcrPageExtraction {
            lines: vec![OcrResult::new("Second session", 0.99, PixelRect::new(10, 10, 130, 22))],
            ..Default::default()
        };
        let gen2 = win.open_with_extraction(img, page2);
        assert!(gen2 > gen1);
        let req2 = win
            .document
            .translation_pane
            .begin_request(win.document.text_utf8().to_string());
        win.translate_in_flight = true;

        let state2 = TranslateSessionState {
            translated_lines: vec!["第二会话译文".to_string()],
            source_lang: "en".to_string(),
            target_lang: "zh-CN".to_string(),
            ..Default::default()
        };
        let state1 = TranslateSessionState {
            translated_lines: vec!["STALE_SESSION_1".to_string()],
            source_lang: "en".to_string(),
            target_lang: "zh-CN".to_string(),
            ..Default::default()
        };
        store_pending_translate_result(gen2, req2, Ok(state2));
        store_pending_translate_result(gen1, req1, Ok(state1));

        win.consume_pending_translate_result_with_token(req1, Some(gen1));
        assert!(win.translate_in_flight);
        assert!(!win.showing_translated);

        let req2_newer = win
            .document
            .translation_pane
            .begin_request(win.document.text_utf8().to_string());
        assert_ne!(req2, req2_newer);
        store_pending_translate_result(
            gen2,
            req2_newer,
            Ok(TranslateSessionState {
                translated_lines: vec!["最新请求译文".to_string()],
                source_lang: "en".to_string(),
                target_lang: "zh-CN".to_string(),
                ..Default::default()
            }),
        );
        win.consume_pending_translate_result(req2);
        assert!(win.translate_in_flight);
        assert!(!win.showing_translated);

        win.consume_pending_translate_result_with_token(req2_newer, Some(gen2));
        assert!(!win.translate_in_flight);
        assert!(win.showing_translated);
        assert_eq!(
            win.translate_state.translated_lines,
            vec!["最新请求译文".to_string()]
        );

        win.close();
        crate::native_win::destroy_native_window("ocr_result_window", &mut win.hwnd_raw);
    }

    #[test]
    fn offscreen_double_buffer_renders_non_blank_workbench_across_open_close_reopen() {
        use std::collections::HashSet;

        let _ui_guard = crate::native_win::lock_test_ui();
        let mut img_data = vec![245u8; 480 * 260 * 4];
        for y in 36..210 {
            for x in 36..440 {
                let i = (y * 480 + x) * 4;
                img_data[i] = 48;
                img_data[i + 1] = 88;
                img_data[i + 2] = 196;
                img_data[i + 3] = 255;
            }
        }
        let img = OcrImage {
            width: 480,
            height: 260,
            format: OcrPixelFormat::Bgra8,
            data: img_data,
        };
        let page = OcrPageExtraction {
            lines: vec![
                OcrResult::new("Hello Tools3000 E2E", 0.99, PixelRect::new(40, 56, 300, 34)),
                OcrResult::new("Invoice Total 128.50", 0.99, PixelRect::new(40, 114, 300, 34)),
            ],
            active_engine: "windows_ocr".to_string(),
            elapsed_ms: 19,
            ..Default::default()
        };

        let mut win = OcrResultWindow::default();
        win.dpi_scale = 1.5;
        let _ = win.open_with_extraction(img.clone(), page.clone());
        let px1 = render::render_backbuffer_pixels_for_test(&mut win, 1040, 680)
            .expect("first open double-buffer render must succeed");
        win.close();
        crate::surface_host::on_all_windows_closed_cold_path();

        let _ = win.open_with_extraction(img, page);
        let px2 = render::render_backbuffer_pixels_for_test(&mut win, 1040, 680)
            .expect("reopen after cold path double-buffer render must succeed");

        for (tag, buf) in [("open1", &px1), ("reopen_after_cold", &px2)] {
            let mut uniq: HashSet<(u8, u8, u8)> = HashSet::new();
            let mut has_source_img_color = false;
            for chunk in buf.as_chunks::<4>().0.iter().step_by(7) {
                let (b, g, r, a) = (chunk[0], chunk[1], chunk[2], chunk[3]);
                assert_eq!(a, 255, "{tag}: 实底工作台像素 Alpha 必须为 255 防止 Mica 透穿");
                uniq.insert((r / 4, g / 4, b / 4));
                if r >= 165 && (60..=115).contains(&g) && b <= 75 {
                    has_source_img_color = true;
                }
            }
            assert!(
                uniq.len() >= 18,
                "{tag}: expected rich UI colors, got only {}",
                uniq.len()
            );
            assert!(has_source_img_color, "{tag}: expected source image color in canvas");
        }
        win.close();
        crate::native_win::destroy_native_window("ocr_result_window", &mut win.hwnd_raw);
    }
}
