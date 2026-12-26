// ─────────────────────────────────────────────────────────────────────────────
// ui_runtime.rs — Tools3000 剪贴板历史原生 Slint 运行时与真视口虚拟化控制器
//
// 核心工程铁律:
//   1. 专用惰性 Slint 线程 (winit with_any_thread(true) + software renderer)，冷态 0 开销；
//   2. 绝不在持有 RefCell 借用期间调用任何 Slint setter / show / invoke（防重入 BorrowError）；
//   3. 自定义 ClipboardListModel (实现 slint::Model)：仅在可视行渲染时按需构造 ClipListItemView
//      并触发异步 WIC 缩略图解码，单行状态变化仅调 notify.row_changed(i) 零全量重建；
//   4. 全量对齐 WebView2 ClipboardApp 全部 100% 功能与快捷键 + 6 项超越体验。
// ─────────────────────────────────────────────────────────────────────────────

mod generated {
    slint::include_modules!();
}

use crate::domain::{
    count_split_lines, format_bytes_compact, format_relative_time, is_screen_pinnable_kind,
    parse_color_formats, parse_file_entries,
};
use crate::font_loader;
use crate::i18n::LocaleBundle;
use crate::media::{DecodedMediaResult, MediaCache, SharedMediaCache};
use crate::protocol::{
    apply_density_scope_hint_decision, collapse_preview_single_line, cycle_list_density_for_state,
    normalize_list_density, page_step_for_density, resolve_effective_list_density,
    resolve_group_slot_index, resolve_next_group_id, sanitize_density_by_category,
    should_show_density_scope_hint, should_show_group_bar, should_trigger_group_switch_key,
    AppMetaDto, AppearancePayload, ClipboardItemDto, DiagnosticsSnapshot, GroupDto,
    GroupsSnapshotDto, NavKeyPayload, QuerySnapshotDto, QueueStateDto, RectSpec, SettingsPayload,
    ShowPayload, WindowStatePayload,
};
use crate::scroll_pool::{
    format_item_display_preview, prefetch_thumbs_around, resolve_row_media_cached,
    rgba_bitmap_to_slint_image as rgba_to_slint_image, SlintImageHandleCache,
    SCROLL_FREEZE_DEBOUNCE_MS,
};
use crate::selection::{
    apply_item_click_selection, apply_range_extend_by_keyboard, apply_select_all,
    apply_toggle_active_selection, prune_selection_state, ClickModifiers, SelectionState,
};
use crate::win32_host::{
    self, activate_window_for_typing, allow_foreground_handoff_if_active, apply_popup_chrome,
    apply_window_rect_two_stage, begin_window_drag_move, begin_window_drag_resize,
    cleanup_thread_local_resources, current_create_hints, ensure_window_subclass,
    extract_win32_hwnd, force_full_window_repaint, force_hide_hwnd,
    hide_hwnd_fast_release_foreground, is_hwnd_foreground, is_ime_composing, is_window_maximized,
    is_window_visible, notify_grab_hover_state, request_begin_native_drag,
    schedule_pointer_grab_reset, set_active_hwnd, set_no_activate_flag, set_no_activate_mode,
    set_window_maximized, set_window_topmost, LocalWin32Event, ScopedLocalHideGuard,
    WindowCreateHintsGuard,
};

pub(crate) use generated::{
    ClipGroupChipView, ClipListItemView, ClipQueueChipView, ClipboardPopupWindow,
    DetailFileItemView, I18nStrings, ThemeTokens,
};
use serde_json::json;
use slint::winit_030::winit::dpi::LogicalSize;
use slint::winit_030::WinitWindowAccessor;
use slint::{
    CloseRequestResponse, Color, ComponentHandle, Image, Model, ModelNotify, ModelRc,
    ModelTracker, SharedString, Timer, TimerMode, VecModel,
};
use std::any::Any;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::CString;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_SHIFT};

pub type ActionCallbackFn = unsafe extern "C" fn(*mut std::ffi::c_void, *const std::ffi::c_char);
pub type NativeDragExecFn =
    unsafe extern "C" fn(*mut std::ffi::c_void, u64, isize, *mut isize) -> i32;

struct CallbackHolder {
    func: ActionCallbackFn,
    user_data: usize,
}

unsafe impl Send for CallbackHolder {}
unsafe impl Sync for CallbackHolder {}

impl CallbackHolder {
    fn emit(&self, json_str: &str) {
        if let Ok(cstr) = CString::new(json_str) {
            unsafe {
                (self.func)(self.user_data as *mut std::ffi::c_void, cstr.as_ptr());
            }
        }
    }
}

#[derive(Clone, Copy)]
struct NativeDragHolder {
    func: NativeDragExecFn,
    user_data: usize,
}

unsafe impl Send for NativeDragHolder {}
unsafe impl Sync for NativeDragHolder {}

impl NativeDragHolder {
    fn exec(&self, item_id: u64, source_hwnd: isize) -> (i32, isize) {
        let mut target_hwnd: isize = 0;
        let status = unsafe {
            (self.func)(
                self.user_data as *mut std::ffi::c_void,
                item_id,
                source_hwnd,
                &mut target_hwnd as *mut isize,
            )
        };
        (status, target_hwnd)
    }
}

static RUNTIME_STARTED: AtomicBool = AtomicBool::new(false);
static RUNTIME_SHUTTING_DOWN: AtomicBool = AtomicBool::new(false);
static RUNTIME_VISIBLE: AtomicBool = AtomicBool::new(false);
static LAST_SHOW_US: AtomicU64 = AtomicU64::new(0);
static COLD_INIT_US: AtomicU64 = AtomicU64::new(0);
static FONT_DECODE_US: AtomicU64 = AtomicU64::new(0);
static NOTO_SC_LOADED: AtomicBool = AtomicBool::new(false);
static NATIVE_DRAG_TRIGGERS: AtomicU64 = AtomicU64::new(0);
static CURRENT_SHOW_EPOCH: AtomicU64 = AtomicU64::new(0);

/// 冷启首次建窗前等待后台思源黑体 WOFF2 解码的有界时间预算（毫秒）：
/// - SSD 实测仅 ~10~25ms，100% 首帧前完成注册，彻底消灭窗口可见瞬间热切字体引发的排版抖动与局部脏区撕裂；
/// - 极端高负载机械盘若超过 120ms 立即零阻塞放行以微软雅黑瞬亮首帧，解码完成后再做整窗全量安全重绘。
const COLD_FONT_FIRST_FRAME_WAIT_MS: u64 = 120;

struct FontPrefetchSlot {
    done: bool,
    consumed: bool,
    sfnt: Option<Vec<u8>>,
    decode_us: u64,
}

fn font_prefetch_gate() -> &'static (Mutex<FontPrefetchSlot>, Condvar) {
    static GATE: OnceLock<(Mutex<FontPrefetchSlot>, Condvar)> = OnceLock::new();
    GATE.get_or_init(|| {
        (
            Mutex::new(FontPrefetchSlot {
                done: false,
                consumed: false,
                sfnt: None,
                decode_us: 0,
            }),
            Condvar::new(),
        )
    })
}

fn take_prefetched_font_if_ready(wait_budget: Duration) -> Option<(Option<Vec<u8>>, u64)> {
    let (lock, cv) = font_prefetch_gate();
    let mut guard = lock.lock().ok()?;
    if guard.consumed {
        return None;
    }
    if !guard.done && !wait_budget.is_zero() {
        let deadline = Instant::now() + wait_budget;
        while !guard.done {
            let now = Instant::now();
            if now >= deadline {
                return None;
            }
            let remaining = deadline.saturating_duration_since(now);
            match cv.wait_timeout(guard, remaining) {
                Ok((g, _)) => guard = g,
                Err(_) => return None,
            }
        }
    }
    if !guard.done || guard.consumed {
        return None;
    }
    guard.consumed = true;
    Some((guard.sfnt.take(), guard.decode_us))
}

fn try_register_prefetched_noto_sc(wait_budget: Duration) -> bool {
    if font_loader::cached_noto_sc_family().is_some() {
        NOTO_SC_LOADED.store(true, Ordering::Release);
        return false;
    }
    let Some((sfnt, decode_us)) = take_prefetched_font_if_ready(wait_budget) else {
        return false;
    };
    let noto_ok = font_loader::register_decoded_noto_sc_sfnt(sfnt).is_some();
    FONT_DECODE_US.store(decode_us, Ordering::Release);
    NOTO_SC_LOADED.store(noto_ok, Ordering::Release);
    noto_ok
}

fn request_full_window_redraw(win: &ClipboardPopupWindow) {
    win.window().request_redraw();
    win.window().with_winit_window(|ww| {
        ww.request_redraw();
    });
    if let Some(hwnd) = extract_win32_hwnd(win.window()) {
        force_full_window_repaint(hwnd);
    }
}

fn global_callback() -> &'static Mutex<Option<CallbackHolder>> {
    static CB: OnceLock<Mutex<Option<CallbackHolder>>> = OnceLock::new();
    CB.get_or_init(|| Mutex::new(None))
}

fn global_native_drag_handler() -> &'static Mutex<Option<NativeDragHolder>> {
    static H: OnceLock<Mutex<Option<NativeDragHolder>>> = OnceLock::new();
    H.get_or_init(|| Mutex::new(None))
}

pub fn set_native_drag_handler(handler: Option<NativeDragExecFn>, user_data: usize) {
    if let Ok(mut g) = global_native_drag_handler().lock() {
        *g = handler.map(|func| NativeDragHolder { func, user_data });
    }
}

fn global_app_dir() -> &'static Mutex<PathBuf> {
    static DIR: OnceLock<Mutex<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| Mutex::new(PathBuf::new()))
}

fn global_blobs_dir() -> &'static Mutex<PathBuf> {
    static DIR: OnceLock<Mutex<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| Mutex::new(PathBuf::new()))
}

fn global_media_cache() -> &'static Mutex<Option<SharedMediaCache>> {
    static MC: OnceLock<Mutex<Option<SharedMediaCache>>> = OnceLock::new();
    MC.get_or_init(|| Mutex::new(None))
}

fn runtime_thread() -> &'static Mutex<Option<JoinHandle<()>>> {
    static H: OnceLock<Mutex<Option<JoinHandle<()>>>> = OnceLock::new();
    H.get_or_init(|| Mutex::new(None))
}

pub(crate) fn is_runtime_started() -> bool {
    RUNTIME_STARTED.load(Ordering::Acquire)
}

pub(crate) fn emit_host_action(payload: serde_json::Value) {
    if let Ok(s) = serde_json::to_string(&payload) {
        emit_host_action_raw(&s);
    }
}

fn emit_host_action_raw(json_str: &str) {
    if let Ok(guard) = global_callback().lock() {
        if let Some(cb) = guard.as_ref() {
            cb.emit(json_str);
        }
    }
}

pub use crate::a11y_theme::{
    resolve_accent_color, resolve_clipboard_accent_color, resolve_clipboard_effective_ui_scale,
    srgb_hex_contrast_ratio, srgb_hex_relative_luminance, verify_high_contrast_tokens_wcag_aaa,
    ClipboardA11yTokens, CLIPBOARD_TEXT_SCALE_EFFECTIVE_MAX,
    CLIPBOARD_TEXT_SCALE_PASSTHROUGH_EPSILON, CLIPBOARD_TEXT_SCALE_SYSTEM_MAX,
    CLIPBOARD_TEXT_SCALE_SYSTEM_MIN,
};
pub(crate) use crate::a11y_theme::clamp_ui_scale;

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn is_ctrl_pressed() -> bool {
    unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 }
}

fn is_shift_pressed() -> bool {
    unsafe { (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 }
}

/// 分组条鼠标滚轮垂直滚动切组阈值（px）：普通机械滚轮单格（20~60px）一格即切，精密触控板平滑累加防连跳。
pub(crate) const GROUP_WHEEL_THRESHOLD_PX: f32 = 18.0;

#[derive(Debug, Default)]
pub(crate) struct GroupWheelAccumulator {
    accumulated_dy: f32,
    last_event_at: Option<Instant>,
}

impl GroupWheelAccumulator {
    /// 消费垂直滚轮增量（正值=向上滚 -> 上一分组 `-1`；负值=向下滚 -> 下一分组 `+1`）。
    pub(crate) fn consume_delta(&mut self, delta_y: f32, now: Instant) -> Option<i32> {
        if !delta_y.is_finite() || delta_y == 0.0 {
            return None;
        }
        if let Some(prev) = self.last_event_at {
            if now.duration_since(prev) > Duration::from_millis(320) {
                self.accumulated_dy = 0.0;
            }
        }
        self.last_event_at = Some(now);
        if (self.accumulated_dy > 0.0 && delta_y < 0.0)
            || (self.accumulated_dy < 0.0 && delta_y > 0.0)
        {
            self.accumulated_dy = 0.0;
        }
        self.accumulated_dy += delta_y;
        if self.accumulated_dy >= GROUP_WHEEL_THRESHOLD_PX {
            self.accumulated_dy = 0.0;
            Some(-1)
        } else if self.accumulated_dy <= -GROUP_WHEEL_THRESHOLD_PX {
            self.accumulated_dy = 0.0;
            Some(1)
        } else {
            None
        }
    }

    pub(crate) fn reset(&mut self) {
        self.accumulated_dy = 0.0;
        self.last_event_at = None;
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 真视口虚拟化列表模型：O(1) 索引查询 + 按需缩略图异步解码 + 局部增量 row_changed
// ─────────────────────────────────────────────────────────────────────────────

pub(crate) struct VirtualListInner {
    pub(crate) items: Vec<ClipboardItemDto>,
    pub(crate) selection: SelectionState,
    pub(crate) dragging_item_id: u64,
    pub(crate) group_names: HashMap<String, String>,
    pub(crate) queue_positions: HashMap<u64, usize>, // history_id -> 1-based remaining pos
    pub(crate) locale: LocaleBundle,
    pub(crate) dpi_scale: f32,
    pub(crate) ui_scale: f32,
    pub(crate) trash_mode: bool,
    pub(crate) trash_retention_days: u32,
    pub(crate) media: Option<SharedMediaCache>,
}

pub(crate) struct ClipboardListModel {
    pub(crate) inner: RefCell<VirtualListInner>,
    image_handles: RefCell<SlintImageHandleCache>,
    notify: ModelNotify,
}

impl ClipboardListModel {
    fn new(media: Option<SharedMediaCache>) -> Self {
        Self {
            inner: RefCell::new(VirtualListInner {
                items: Vec::new(),
                selection: SelectionState::default(),
                dragging_item_id: 0,
                group_names: HashMap::new(),
                queue_positions: HashMap::new(),
                locale: LocaleBundle::default(),
                dpi_scale: 1.0,
                ui_scale: 1.0,
                trash_mode: false,
                trash_retention_days: 7,
                media,
            }),
            image_handles: RefCell::new(SlintImageHandleCache::default()),
            notify: ModelNotify::default(),
        }
    }

    pub(crate) fn reset_all(&self) {
        self.notify.reset();
    }

    fn notify_row_changed(&self, row: usize) {
        self.notify.row_changed(row);
    }

    fn notify_rows_changed(&self, rows: &[usize]) {
        for &r in rows {
            self.notify.row_changed(r);
        }
    }

    fn notify_rows_added(&self, index: usize, count: usize) {
        if count > 0 {
            self.notify.row_added(index, count);
        }
    }

    /// 增量逐行刷新：避免 ModelNotify::reset() 重建可视卡片并重置滚动条或破坏进行中的 TouchArea 状态
    fn notify_all_rows_changed(&self) {
        let len = self.inner.borrow().items.len();
        for i in 0..len {
            self.notify.row_changed(i);
        }
    }
}

impl Model for ClipboardListModel {
    type Data = ClipListItemView;

    fn row_count(&self) -> usize {
        self.inner.borrow().items.len()
    }

    fn row_data(&self, row: usize) -> Option<Self::Data> {
        let inner = self.inner.borrow();
        let item = inner.items.get(row)?;
        let now = now_epoch_ms();

        let slot_label = if !inner.trash_mode && row < 9 { (row + 1).to_string() } else { String::new() };
        let checked_pos = inner.selection.selected_ids.iter().position(|&id| id == item.id);
        let checked = checked_pos.is_some();
        let order_badge = checked_pos.map(|p| (p + 1).to_string()).unwrap_or_default();
        let selected = row == inner.selection.active_index;
        let queue_badge = inner
            .queue_positions
            .get(&item.id)
            .map(|p| format!("Q{}", p))
            .unwrap_or_default();
        let copy_count_label = if item.copy_count > 1 {
            format!("x{}", item.copy_count)
        } else {
            String::new()
        };
        let group_label = if item.group_id.is_empty() {
            String::new()
        } else {
            inner.group_names.get(&item.group_id).cloned().unwrap_or_default()
        };

        let meta_left = match item.kind.as_str() {
            "image" => format!(
                "{}x{} · {}",
                item.image_width,
                item.image_height,
                format_bytes_compact(item.byte_size)
            ),
            "files" => {
                let count = item.line_count.max(1).to_string();
                inner.locale.tr_fmt("filesCountBadge", &[("count", &count)])
            }
            _ => format!("{} {}", item.char_count, inner.locale.tr("charsUnit")),
        };
        let meta_right = if inner.trash_mode { crate::trash_ops::format_trash_remaining_label(item.deleted_at_ms, inner.trash_retention_days, now, &inner.locale) } else { format_relative_time(item.updated_at, now) };

        let color_swatch = if item.kind == "color" {
            parse_color_formats(&item.color_hex)
                .map(|c| Color::from_argb_u8(c.a, c.r, c.g, c.b))
                .unwrap_or_else(|| Color::from_rgb_u8(0x3b, 0x82, 0xf6))
        } else {
            Color::from_argb_u8(0, 0, 0, 0)
        };

        let (source_app_name, source_app_icon, has_source_icon, thumb, has_thumb) = {
            let mut handles = self.image_handles.borrow_mut();
            resolve_row_media_cached(
                inner.media.as_ref(),
                &mut handles,
                row,
                item,
                inner.dpi_scale,
                inner.ui_scale,
            )
        };

        let display_preview = format_item_display_preview(item);
        let single_line_preview = if item.kind == "text" && !item.note.trim().is_empty() {
            collapse_preview_single_line(&format!("[{}] {}", item.note.trim(), display_preview))
        } else {
            collapse_preview_single_line(&display_preview)
        };

        Some(ClipListItemView {
            index: row as i32,
            item_id: SharedString::from(item.id.to_string()),
            kind: SharedString::from(item.kind.as_str()),
            note: SharedString::from(item.note.trim()),
            preview: SharedString::from(display_preview),
            single_line_preview: SharedString::from(single_line_preview),
            meta_left: SharedString::from(meta_left),
            meta_right: SharedString::from(meta_right),
            slot_label: SharedString::from(slot_label),
            source_app_name: SharedString::from(source_app_name),
            source_app_icon,
            has_source_icon,
            thumb,
            has_thumb,
            color_swatch,
            color_hex: SharedString::from(item.color_hex.as_str()),
            has_rich_text: item.has_rich_text,
            group_label: SharedString::from(group_label),
            queue_badge: SharedString::from(queue_badge),
            copy_count_label: SharedString::from(copy_count_label),
            pinned: item.pinned,
            selected,
            checked,
            order_badge: SharedString::from(order_badge),
            dragging: inner.dragging_item_id != 0 && inner.dragging_item_id == item.id,
        })
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 线程本地 Slint UI 状态机（绝不在 RefCell 借用期间调用 Slint 属性 setter）
// ─────────────────────────────────────────────────────────────────────────────

struct PendingHwndInit {
    needs_init: bool,
    rect: RectSpec,
    dark: bool,
    no_activate: bool,
    pinned: bool,
    maximized: bool,
    show_start: Option<Instant>,
}

impl Default for PendingHwndInit {
    fn default() -> Self {
        Self {
            needs_init: false,
            rect: RectSpec::default(),
            dark: false,
            no_activate: true,
            pinned: false,
            maximized: false,
            show_start: None,
        }
    }
}

pub(crate) struct UiControllerState {
    window: Option<ClipboardPopupWindow>,
    pub(crate) list_model: Rc<ClipboardListModel>,
    pub(crate) locale: LocaleBundle,
    dark: bool,
    accent_color: String,
    font_family_pref: String,
    ui_scale: f32,
    pub(crate) settings: SettingsPayload,
    window_state: WindowStatePayload,
    groups: Vec<GroupDto>,
    queue_state: QueueStateDto,
    detail_texts: HashMap<u64, String>,
    detail_sidecar_ids: HashSet<u64>,
    total_count: u64,
    pinned_count: u64,
    pub(crate) search_query: String,
    filter_kind: String,
    active_group_id: String,
    pub(crate) multi_select_mode: bool,
    merge_sep_index: i32,
    ctx_menu_row: i32,
    last_reported_preview_image_id: u64,
    last_click_item_id: u64,
    last_click_instant: Option<Instant>,
    suppress_next_click_item_id: u64,
    pub(crate) latest_query_seq: u64,
    toast_timer: Option<Timer>,
    search_debounce_timer: Option<Timer>,
    suppress_click_timer: Option<Timer>,
    pub(crate) clear_confirm_timer: Option<Timer>,
    scroll_idle_timer: Option<Timer>,
    hover_preview: crate::hover_preview::HoverPreviewState,
    pub(crate) trash: crate::trash_ops::TrashUiState,
    pub(crate) pin_order: crate::pin_order::PinOrderUiState,
    pending_init: PendingHwndInit,
    pending_fixed_toast: bool,
    density_scope_hint_visible: bool,
    group_wheel_acc: GroupWheelAccumulator,
    group_scroll_revision: i32,
}

impl UiControllerState {
    fn new(media: Option<SharedMediaCache>) -> Self {
        Self {
            window: None,
            list_model: Rc::new(ClipboardListModel::new(media)),
            locale: LocaleBundle::default(),
            dark: false,
            accent_color: "blue".to_string(),
            font_family_pref: "auto".to_string(),
            ui_scale: 1.0,
            settings: SettingsPayload {
                auto_paste: true,
                hide_on_blur: true,
                hide_on_paste: true,
                keep_open_after_drag: true,
                list_density: "comfortable".to_string(),
                window_position_mode: "follow_mouse".to_string(),
                paste_queue_paste_hotkey: "Alt+Q".to_string(),
                paste_queue_record_hotkey: "Alt+Shift+Q".to_string(),
                pin_paste_hotkey: "F3".to_string(),
                ..Default::default()
            },
            window_state: WindowStatePayload::default(),
            groups: Vec::new(),
            queue_state: QueueStateDto::default(),
            detail_texts: HashMap::new(),
            detail_sidecar_ids: HashSet::new(),
            total_count: 0,
            pinned_count: 0,
            search_query: String::new(),
            filter_kind: "all".to_string(),
            active_group_id: String::new(),
            multi_select_mode: false,
            merge_sep_index: 0,
            ctx_menu_row: -1,
            last_reported_preview_image_id: 0,
            last_click_item_id: 0,
            last_click_instant: None,
            suppress_next_click_item_id: 0,
            latest_query_seq: 0,
            toast_timer: None,
            search_debounce_timer: None,
            suppress_click_timer: None,
            clear_confirm_timer: None,
            scroll_idle_timer: None,
            hover_preview: crate::hover_preview::HoverPreviewState::default(),
            trash: crate::trash_ops::TrashUiState::default(),
            pin_order: crate::pin_order::PinOrderUiState::default(),
            pending_init: PendingHwndInit::default(),
            pending_fixed_toast: false,
            density_scope_hint_visible: false,
            group_wheel_acc: GroupWheelAccumulator::default(),
            group_scroll_revision: 0,
        }
    }
}

/// 纯函数：根据归组模式解析目标条目 ID 列表，严禁在持有 UI_STATE 借用期间回查 Slint 窗口（根治 #119）。
fn resolve_assign_group_item_ids(
    inner: &VirtualListInner,
    mode: i32,
    ctx_menu_row: i32,
) -> Vec<u64> {
    match mode {
        2 => inner.selection.selected_ids.clone(),
        3 => {
            if ctx_menu_row >= 0 {
                inner
                    .items
                    .get(ctx_menu_row as usize)
                    .map(|i| vec![i.id])
                    .unwrap_or_default()
            } else {
                Vec::new()
            }
        }
        _ => inner
            .items
            .get(inner.selection.active_index)
            .map(|i| vec![i.id])
            .unwrap_or_default(),
    }
}

/// 防波堤包装：阻断单个 Slint UI 回调中的任何未预期 panic 穿透事件循环杀死 Tools3000-ClipSlint 线程。
pub(crate) fn run_ui_callback_guarded(f: impl FnOnce()) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
}

/// 纯函数：当列表非空但 active_index 因删条目/筛选越界时安全夹紧到有效末尾项（空列表返回 None），
/// 杜绝激活行越界导致按下 Enter 静默无反应。
#[inline]
pub(crate) fn resolve_clamped_active_index(active_index: usize, item_count: usize) -> Option<usize> {
    if item_count == 0 {
        None
    } else {
        Some(active_index.min(item_count - 1))
    }
}

#[inline]
pub(crate) fn resolve_image_item_id_for_row(items: &[ClipboardItemDto], idx: usize) -> Option<u64> {
    items.get(idx).filter(|i| i.kind == "image").map(|i| i.id)
}

#[inline]
fn emit_edit_image_action(id: u64) {
    emit_host_action(json!({"action": "editImage", "id": id}));
}

/// 当窗口处于交互聚焦态（!no_activate_mode）且未处于编辑器/浮层模态时，平滑将 Slint 内部焦点归还给 root key-scope，
/// 确保点击列表卡片、切分类/切组、关闭右键菜单或退出编辑后键盘导航与 Enter 粘贴立即可用。
pub(crate) fn restore_root_focus_if_interactive(win: &ClipboardPopupWindow) {
    if win32_host::is_no_activate_mode() {
        return;
    }
    let editing_or_modal = win.get_detail_is_editing()
        || win.get_creating_group()
        || !win.get_renaming_group_id().is_empty()
        || win.get_group_picker_mode() != 0
        || win.get_ctx_menu_open();
    if !editing_or_modal {
        win.invoke_reset_focus_to_root();
    }
}

thread_local! {
    static UI_STATE: RefCell<Option<UiControllerState>> = const { RefCell::new(None) };
}

pub(crate) fn with_state<R>(f: impl FnOnce(&mut UiControllerState) -> R) -> Option<R> {
    UI_STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        borrow.as_mut().map(f)
    })
}

pub(crate) fn clone_window() -> Option<ClipboardPopupWindow> {
    UI_STATE.with(|cell| {
        cell.borrow()
            .as_ref()
            .and_then(|s| s.window.as_ref().map(|w| w.clone_strong()))
    })
}

fn apply_i18n_and_theme_to_window(win: &ClipboardPopupWindow) {
    let caps = tools3000_win32_shell::runtime_capabilities();
    win32_host::sync_last_caps_revision(caps.revision);
    let (
        dark,
        accent_col,
        font_family,
        is_rtl,
        effective_ui_scale,
        locale,
        total_count,
        settings,
        queue,
        sel_cnt,
    ) = match with_state(|st| {
        let accent_col =
            resolve_clipboard_accent_color(&st.accent_color, st.dark, caps.high_contrast);
        let effective_ui_scale =
            resolve_clipboard_effective_ui_scale(st.ui_scale, caps.text_scale_factor);
        st.list_model.inner.borrow_mut().ui_scale = effective_ui_scale;
        let bundled_noto = if font_loader::is_system_font_preferred(&st.font_family_pref) {
            None
        } else {
            font_loader::cached_noto_sc_family()
        };
        let font_family = st
            .locale
            .lang
            .primary_font_family(bundled_noto)
            .to_string();
        (
            st.dark,
            accent_col,
            font_family,
            st.locale.is_rtl,
            effective_ui_scale,
            st.locale.clone(),
            st.total_count,
            st.settings.clone(),
            st.queue_state.clone(),
            st.list_model.inner.borrow().selection.selected_ids.len(),
        )
    }) {
        Some(v) => v,
        None => return,
    };

    let tokens = win.global::<ThemeTokens>();
    tokens.invoke_sync_palette(dark);
    tokens.set_high_contrast(caps.high_contrast);
    tokens.set_reduced_motion(caps.reduced_motion);
    tokens.set_accent(accent_col);
    tokens.set_font_family(SharedString::from(font_family));
    tokens.set_is_rtl(is_rtl);
    tokens.set_ui_scale(effective_ui_scale);

    let tr = win.global::<I18nStrings>();
    tr.set_popup_title(SharedString::from(locale.tr("popupTitle")));
    tr.set_search_placeholder(SharedString::from(locale.tr("searchPlaceholder")));
    tr.set_filter_all(SharedString::from(locale.tr("filterAll")));
    tr.set_filter_pinned(SharedString::from(locale.tr("filterPinned")));
    tr.set_filter_text(SharedString::from(locale.tr("filterText")));
    tr.set_filter_image(SharedString::from(locale.tr("filterImage")));
    tr.set_filter_files(SharedString::from(locale.tr("filterFiles")));
    tr.set_filter_color(SharedString::from(locale.tr("filterColor")));
    tr.set_hide_pinned_btn(SharedString::from(locale.tr("hidePinnedBtn")));
    tr.set_show_pinned_btn(SharedString::from(locale.tr("showPinnedBtn")));
    tr.set_queue_btn(SharedString::from(locale.tr("queueBtn")));
    tr.set_multi_select_btn(SharedString::from(locale.tr("multiSelectBtn")));
    tr.set_total_count_text(SharedString::from(
        locale.tr_fmt("totalCountBadge", &[("count", &total_count.to_string())]),
    ));
    tr.set_group_all(SharedString::from(locale.tr("groupAll")));
    tr.set_group_none(SharedString::from(locale.tr("groupNone")));
    tr.set_new_group_btn(SharedString::from(locale.tr("newGroupBtn")));
    tr.set_new_group_placeholder(SharedString::from(locale.tr("newGroupPlaceholder")));
    tr.set_loading(SharedString::from(locale.tr("loading")));
    tr.set_empty_hint(SharedString::from(locale.tr("emptyHint")));
    tr.set_select_item_hint(SharedString::from(locale.tr("selectItemHint")));
    tr.set_rich_text_badge(SharedString::from(locale.tr("richTextBadge")));
    tr.set_rich_text_preserved(SharedString::from(locale.tr("richTextPreserved")));
    tr.set_action_paste(SharedString::from(locale.tr("actionPaste")));
    tr.set_action_paste_plain(SharedString::from(locale.tr("actionPastePlain")));
    tr.set_action_copy_only(SharedString::from(locale.tr("actionCopyOnly")));
    tr.set_action_add_to_queue(SharedString::from(locale.tr("actionAddToQueue")));
    tr.set_action_edit(SharedString::from(locale.tr("actionEdit")));
    tr.set_action_save_edit(SharedString::from(locale.tr("actionSaveEdit")));
    tr.set_action_cancel_edit(SharedString::from(locale.tr("actionCancelEdit")));
    tr.set_action_pin_image(SharedString::from(locale.tr("actionPinImage")));
    tr.set_action_pin_to_screen(SharedString::from(locale.tr("actionPinToScreen")));
    let reannotate_label = SharedString::from(locale.tr("reannotateImageBtn"));
    tr.set_action_reannotate(reannotate_label.clone());
    tr.set_action_ocr_image(SharedString::from(locale.tr("actionOcrImage")));
    tr.set_action_translate_image(SharedString::from(locale.tr("actionTranslateImage")));
    tr.set_action_pin(SharedString::from(locale.tr("actionPin")));
    tr.set_action_unpin(SharedString::from(locale.tr("actionUnpin")));
    tr.set_action_delete(SharedString::from(locale.tr("actionDelete")));
    tr.set_open_folder_btn(SharedString::from(locale.tr("openFolderBtn")));
    tr.set_copy_paths_btn(SharedString::from(locale.tr("copyPathsBtn")));
    tr.set_file_missing_tag(SharedString::from(locale.tr("fileMissingTag")));
    tr.set_open_viewer_btn(SharedString::from(locale.tr("openViewerBtn")));
    tr.set_save_image_as_btn(SharedString::from(locale.tr("saveImageAsBtn")));
    tr.set_queue_paste_next_btn(SharedString::from(locale.tr("queuePasteNextBtn")));
    tr.set_queue_autofill_btn(SharedString::from(locale.tr("queueAutoFillBtn")));
    tr.set_queue_stop_autofill_btn(SharedString::from(locale.tr("queueStopAutoFillBtn")));
    tr.set_queue_step_back_btn(SharedString::from(locale.tr("queueStepBackBtn")));
    tr.set_queue_skip_btn(SharedString::from(locale.tr("queueSkipBtn")));
    tr.set_queue_loop_btn(SharedString::from(locale.tr("queueLoopBtn")));
    tr.set_queue_clear_btn(SharedString::from(locale.tr("queueClearBtn")));
    tr.set_select_all(SharedString::from(locale.tr("selectAll")));
    tr.set_clear_selection(SharedString::from(locale.tr("clearSelection")));
    tr.set_batch_paste_queue(SharedString::from(locale.tr("batchPasteQueue")));
    tr.set_batch_merge_paste(SharedString::from(locale.tr("batchMergePaste")));
    tr.set_batch_move_to_group(SharedString::from(locale.tr("batchMoveToGroup")));
    tr.set_sep_newline(SharedString::from(locale.tr("sepNewline")));
    tr.set_sep_blank_line(SharedString::from(locale.tr("sepBlankLine")));
    tr.set_sep_space(SharedString::from(locale.tr("sepSpace")));
    tr.set_hint_quick_paste(SharedString::from(locale.tr("hintQuickPaste")));
    tr.set_hint_paste(SharedString::from(locale.tr("hintPaste")));
    tr.set_hint_plain_text(SharedString::from(locale.tr("hintPlainText")));
    tr.set_hint_multi_select(SharedString::from(locale.tr("hintMultiSelect")));
    tr.set_hint_drag_key(SharedString::from(locale.tr("hintDragKey")));
    tr.set_hint_drag_paste(SharedString::from(locale.tr("hintDragPaste")));
    tr.set_hint_close(SharedString::from(locale.tr("hintClose")));
    tr.set_persisted_badge(SharedString::from(locale.tr("persistedBadge")));
    tr.set_context_move_to_group(SharedString::from(locale.tr("contextMoveToGroup")));
    tr.set_drag_to_group_tip(SharedString::from(locale.tr("dragToGroupTip")));
    tr.set_tip_fix_placement(SharedString::from(locale.tr("fixPlacement")));
    tr.set_tip_unfix_placement(SharedString::from(locale.tr("unfixPlacement")));
    tr.set_tip_pin_window(SharedString::from(locale.tr("pinWindow")));
    tr.set_tip_unpin_window(SharedString::from(locale.tr("unpinWindow")));
    tr.set_tip_maximize_window(SharedString::from(locale.tr("maximizeWindow")));
    tr.set_tip_restore_window(SharedString::from(locale.tr("restoreWindow")));
    tr.set_tip_close_window(SharedString::from(locale.tr("closeWindow")));
    tr.set_tip_clear_search(SharedString::from(locale.tr("clearSearch")));
    tr.set_tip_hide_pinned(SharedString::from(locale.tr("hidePinnedTip")));
    tr.set_tip_show_pinned(SharedString::from(locale.tr("showPinnedTip")));
    tr.set_tip_multi_select(SharedString::from(locale.tr("multiSelectTip")));
    tr.set_tip_clear_history(SharedString::from(locale.tr("clearHistoryBtn")));
    tr.set_clear_history_short(SharedString::from(locale.tr("clearHistoryShort")));
    tr.set_confirm_clear_history_btn(SharedString::from(locale.tr("confirmClearHistoryBtn")));
    tr.set_density_comfortable(SharedString::from(locale.tr("densityComfortable")));
    tr.set_density_standard(SharedString::from(locale.tr("densityStandard")));
    tr.set_density_compact(SharedString::from(locale.tr("densityCompact")));
    tr.set_tooltip_list_density(SharedString::from(locale.tr("tooltipListDensity")));
    tr.set_density_scope_hint_text(SharedString::from(locale.tr("densityScopeHintText")));
    tr.set_density_scope_hint_enable_btn(SharedString::from(locale.tr("densityScopeHintEnableBtn")));
    tr.set_density_scope_hint_keep_btn(SharedString::from(locale.tr("densityScopeHintKeepBtn")));
    tr.set_tip_show_preview_pane(SharedString::from(locale.tr("tipShowPreviewPane")));
    tr.set_tip_hide_preview_pane(SharedString::from(locale.tr("tipHidePreviewPane")));
    tr.set_tip_enable_minimal_mode(SharedString::from(locale.tr("tipEnableMinimalMode")));
    tr.set_tip_disable_minimal_mode(SharedString::from(locale.tr("tipDisableMinimalMode")));
    tr.set_action_edit_note(SharedString::from(locale.tr("actionEditNote")));
    tr.set_add_note_hint(SharedString::from(locale.tr("addNoteHint")));
    tr.set_note_placeholder(SharedString::from(locale.tr("notePlaceholder")));

    let pin_img_label = if settings.pin_paste_hotkey.trim().is_empty() {
        locale.tr("actionPinImage")
    } else {
        locale.tr_fmt(
            "actionPinImageWithShortcut",
            &[("shortcut", settings.pin_paste_hotkey.trim())],
        )
    };
    win.set_detail_pin_image_label(SharedString::from(pin_img_label));
    win.set_detail_reannotate_image_label(reannotate_label);
    win.set_detail_editable_layers_badge(SharedString::from(locale.tr("editableLayersBadge")));

    sync_queue_bar_to_window(win, &locale, &settings, &queue);
    sync_selection_bar_to_window(win, &locale, sel_cnt);
    crate::trash_ops::sync_trash_i18n_and_chrome(win);
    crate::pin_order::sync_pin_order_i18n(win);
}

fn sync_queue_bar_to_window(
    win: &ClipboardPopupWindow,
    locale: &LocaleBundle,
    settings: &SettingsPayload,
    queue: &QueueStateDto,
) {
    win.set_queue_active(queue.active);
    win.set_queue_recording(queue.recording);
    win.set_queue_loop_mode(queue.loop_mode);
    win.set_queue_auto_filling(queue.auto_filling);

    let pill_label = if queue.recording {
        locale.tr_fmt("queueRecordingBtn", &[("count", &queue.total_count.to_string())])
    } else {
        locale.tr("queueBtn")
    };
    win.set_queue_pill_label(SharedString::from(pill_label));

    let status_badge = if queue.recording {
        locale.tr_fmt("queueStatusRecording", &[("count", &queue.total_count.to_string())])
    } else {
        let cur = (queue.current_index + 1).min(queue.total_count.max(1));
        locale.tr_fmt(
            "queueStatusProgress",
            &[("current", &cur.to_string()), ("total", &queue.total_count.to_string())],
        )
    };
    win.set_queue_status_badge(SharedString::from(status_badge));

    let hk = if settings.paste_queue_paste_hotkey.trim().is_empty() {
        "Alt+Q"
    } else {
        settings.paste_queue_paste_hotkey.trim()
    };
    let hint = if settings.paste_queue_hijack_ctrl_v {
        locale.tr_fmt("queueModeHijackHint", &[("hotkey", hk)])
    } else {
        locale.tr_fmt("queueModeSafeHint", &[("hotkey", hk)])
    };
    win.set_queue_mode_hint(SharedString::from(hint));

    let chips: Vec<ClipQueueChipView> = queue
        .items
        .iter()
        .map(|qi| ClipQueueChipView {
            queue_item_id: SharedString::from(qi.queue_item_id.to_string()),
            index: qi.index as i32,
            label: SharedString::from(qi.preview.as_str()),
            is_current: qi.is_current,
            is_done: qi.is_done,
        })
        .collect();
    win.set_queue_items(ModelRc::new(VecModel::from(chips)));
}

fn sync_selection_bar_to_window(
    win: &ClipboardPopupWindow,
    locale: &LocaleBundle,
    selected_count: usize,
) {
    let textable_count = with_state(|st| {
        let inner = st.list_model.inner.borrow();
        let selected_set: std::collections::HashSet<u64> =
            inner.selection.selected_ids.iter().copied().collect();
        inner
            .items
            .iter()
            .filter(|i| selected_set.contains(&i.id) && i.kind != "image")
            .count()
    })
    .unwrap_or(0);

    win.set_selected_count(selected_count as i32);
    win.set_selected_textable_count(textable_count as i32);
    win.set_selected_count_label(SharedString::from(
        locale.tr_fmt("selectedCount", &[("count", &selected_count.to_string())]),
    ));
    win.set_batch_delete_label(SharedString::from(
        locale.tr_fmt("batchDelete", &[("count", &selected_count.to_string())]),
    ));
}

fn sync_groups_to_window(win: &ClipboardPopupWindow) {
    let (groups, active_id, active_slot) = match with_state(|st| {
        let slot = resolve_group_slot_index(&st.groups, &st.active_group_id);
        (st.groups.clone(), st.active_group_id.clone(), slot)
    }) {
        Some(v) => v,
        None => return,
    };
    let chips: Vec<ClipGroupChipView> = groups
        .iter()
        .map(|g| ClipGroupChipView {
            id: SharedString::from(g.id.as_str()),
            name: SharedString::from(g.name.as_str()),
            count: g.count as i32,
            active: g.id == active_id,
        })
        .collect();
    win.set_groups(ModelRc::new(VecModel::from(chips)));
    win.set_active_group_id(SharedString::from(active_id));
    win.set_active_group_slot(active_slot as i32);
}

fn select_group_by_id(gid: String) {
    let creating_group = clone_window().map(|w| w.get_creating_group()).unwrap_or(false);
    let scroll_rev = with_state(|st| {
        st.active_group_id = gid;
        {
            let mut inner = st.list_model.inner.borrow_mut();
            inner.selection.active_index = 0;
            inner.selection.anchor_id = None;
        }
        if should_show_group_bar(st.groups.len(), creating_group, &st.active_group_id) {
            st.group_scroll_revision = st.group_scroll_revision.wrapping_add(1);
            Some(st.group_scroll_revision)
        } else {
            None
        }
    })
    .flatten();
    if let Some(w) = clone_window() {
        if w.get_ctx_menu_open() {
            w.set_ctx_menu_open(false);
        }
        sync_groups_to_window(&w);
        if let Some(rev) = scroll_rev {
            w.set_group_scroll_revision(rev);
        }
        w.invoke_scroll_list_to_row(0);
        if !w.get_search_input_focused() {
            restore_root_focus_if_interactive(&w);
        }
    }
    trigger_host_query();
}

fn cycle_group(step: i32) {
    let next = with_state(|st| resolve_next_group_id(&st.groups, &st.active_group_id, step))
        .flatten();
    if let Some(next_gid) = next {
        select_group_by_id(next_gid);
    }
}

pub(crate) fn sync_detail_pane_to_window(win: &ClipboardPopupWindow) {
    let scale = win.window().scale_factor().max(1.0);
    let phys_size = win.window().size();
    let log_w = (phys_size.width as f32 / scale).max(760.0);
    let log_h = (phys_size.height as f32 / scale).max(560.0);
    let preview_max_w = ((log_w * (1.0 - win.get_split_ratio())).max(220.0) * scale)
        .round() as u32;
    let preview_max_h = ((log_h * 0.52).max(160.0) * scale).round() as u32;

    enum DetailPlan {
        Empty {
            report_preview_image_id: Option<u64>,
        },
        Populated {
            item: ClipboardItemDto,
            full_text: String,
            needs_fetch_detail: bool,
            group_label: String,
            app_name: String,
            app_icon: Option<Image>,
            preview_img: Option<Image>,
            has_sidecar: bool,
            locale: LocaleBundle,
            report_preview_image_id: Option<u64>,
        },
    }

    let f3_paused = win.get_detail_is_editing()
        || win.get_creating_group()
        || !win.get_renaming_group_id().is_empty()
        || !win.get_editing_note_item_id().is_empty()
        || win.get_ctx_menu_open()
        || win.get_group_picker_mode() != 0;

    let plan = match with_state(|st| {
        let active_item = {
            let mut inner = st.list_model.inner.borrow_mut();
            resolve_clamped_active_index(inner.selection.active_index, inner.items.len()).map(|idx| {
                if inner.selection.active_index != idx {
                    inner.selection.active_index = idx;
                    inner.selection.anchor_id = Some(inner.items[idx].id);
                }
                inner.items[idx].clone()
            })
        };
        let Some(item) = active_item else {
            let report = if st.last_reported_preview_image_id != 0 {
                st.last_reported_preview_image_id = 0;
                Some(0)
            } else {
                None
            };
            return DetailPlan::Empty {
                report_preview_image_id: report,
            };
        };

        let target_img_id = if !f3_paused && item.kind == "image" {
            item.id
        } else {
            0
        };
        let report_preview_image_id = if st.last_reported_preview_image_id != target_img_id {
            st.last_reported_preview_image_id = target_img_id;
            Some(target_img_id)
        } else {
            None
        };

        let cached_full = st.detail_texts.get(&item.id).cloned();
        // 对所有非图片条目统一按需拉取完整原文，杜绝 <=300 字符短文本因预览折叠前导缩进而失真
        let needs_fetch_detail = item.kind != "image" && cached_full.is_none();
        let full_text = cached_full
            .or_else(|| item.text.clone())
            .unwrap_or_else(|| item.preview.clone());

        let group_label = if item.group_id.is_empty() {
            String::new()
        } else {
            st.groups
                .iter()
                .find(|g| g.id == item.group_id)
                .map(|g| g.name.clone())
                .unwrap_or_default()
        };

        let (app_name, app_icon, preview_img) = {
            let inner = st.list_model.inner.borrow();
            if let Some(mc) = &inner.media {
                if let Ok(mut guard) = mc.lock() {
                    let name = guard.app_display_name(&item.source_app);
                    let icon = guard.get_app_icon(&item.source_app).map(rgba_to_slint_image);
                    let pimg = if item.kind == "image" && !item.image_file.is_empty() {
                        guard
                            .request_preview(item.id, &item.image_file, preview_max_w, preview_max_h)
                            .map(|b| rgba_to_slint_image(&b))
                    } else {
                        None
                    };
                    (name, icon, pimg)
                } else {
                    (crate::domain::fallback_app_display_name(&item.source_app), None, None)
                }
            } else {
                (crate::domain::fallback_app_display_name(&item.source_app), None, None)
            }
        };

        let has_sidecar = st.detail_sidecar_ids.contains(&item.id);
        DetailPlan::Populated {
            item, full_text, needs_fetch_detail, group_label, app_name, app_icon, preview_img, has_sidecar,
            locale: st.locale.clone(), report_preview_image_id,
        }
    }) {
        Some(p) => p,
        None => return,
    };

    match plan {
        DetailPlan::Empty {
            report_preview_image_id,
        } => {
            if let Some(id) = report_preview_image_id {
                emit_host_action(json!({"action": "setActivePreviewTarget", "imageItemId": id}));
            }
            win.set_detail_has_selection(false);
            win.set_detail_note(SharedString::default());
            win.set_detail_is_editing(false);
            win.set_detail_has_preview_image(false);
            win.set_detail_preview_image(Image::default());
            win.set_detail_image_has_sidecar(false);
        }
        DetailPlan::Populated {
            item, full_text, needs_fetch_detail, group_label, app_name, app_icon, preview_img, has_sidecar,
            locale, report_preview_image_id,
        } => {
            if let Some(img_id) = report_preview_image_id {
                emit_host_action(json!({"action": "setActivePreviewTarget", "imageItemId": img_id}));
            }
            if needs_fetch_detail {
                emit_host_action(json!({"action": "getItem", "id": item.id}));
            }

            win.set_detail_has_selection(true);
            win.set_detail_item_id(SharedString::from(item.id.to_string()));
            win.set_detail_kind(SharedString::from(item.kind.as_str()));
            win.set_detail_note(SharedString::from(item.note.trim()));
            win.set_detail_source_app_name(SharedString::from(app_name));
            win.set_detail_has_source_icon(app_icon.is_some());
            win.set_detail_source_app_icon(app_icon.unwrap_or_default());
            win.set_detail_has_rich_text(item.has_rich_text);
            win.set_detail_pinned(item.pinned);
            win.set_detail_group_label(SharedString::from(group_label));
            win.set_detail_text(SharedString::from(full_text.as_str()));

            let split_cnt = if item.kind == "text" || item.kind == "color" {
                count_split_lines(&full_text)
            } else {
                0
            };
            win.set_detail_split_line_count(split_cnt as i32);
            if split_cnt >= 2 {
                win.set_detail_split_lines_label(SharedString::from(locale.tr_fmt(
                    "actionSplitLinesQueue",
                    &[("count", &split_cnt.to_string())],
                )));
            }

            if item.kind == "image" {
                win.set_detail_has_preview_image(preview_img.is_some());
                win.set_detail_preview_image(preview_img.unwrap_or_default());
                win.set_detail_image_has_sidecar(has_sidecar);
                win.set_detail_image_meta_badge(SharedString::from(format!("{} x {} · {}", item.image_width, item.image_height, format_bytes_compact(item.byte_size))));
            } else {
                win.set_detail_has_preview_image(false);
                win.set_detail_preview_image(Image::default());
                win.set_detail_image_has_sidecar(false);
                win.set_detail_image_meta_badge(SharedString::default());
            }

            if item.kind == "color" {
                if let Some(cf) = parse_color_formats(&item.color_hex)
                    .or_else(|| parse_color_formats(&full_text))
                {
                    win.set_detail_color_swatch(Color::from_argb_u8(cf.a, cf.r, cf.g, cf.b));
                    win.set_detail_color_hex(SharedString::from(cf.hex));
                    win.set_detail_color_rgb(SharedString::from(cf.rgb));
                    win.set_detail_color_hsl(SharedString::from(cf.hsl));
                } else {
                    win.set_detail_color_hex(SharedString::from(item.color_hex.as_str()));
                    win.set_detail_color_rgb(SharedString::default());
                    win.set_detail_color_hsl(SharedString::default());
                }
            }

            if item.kind == "files" {
                // 0 磁盘 I/O 秒画文件列表；存在性与目录状态交由 T3k-ClipMedia 低优后台线程异步探测，
                // 彻底避免休眠机械盘 (Spin-up 3~5s) 或离线 SMB 网络路径卡死 UI 事件循环！
                let parsed = parse_file_entries(&full_text, false);
                let count_str = parsed.len().to_string();
                win.set_detail_files_count_label(SharedString::from(
                    locale.tr_fmt("filesCountBadge", &[("count", &count_str)]),
                ));
                let views: Vec<DetailFileItemView> = parsed
                    .into_iter()
                    .map(|f| DetailFileItemView {
                        full_path: SharedString::from(f.full_path),
                        file_name: SharedString::from(f.file_name),
                        parent_dir: SharedString::from(f.parent_dir),
                        exists: f.exists,
                        is_dir: f.is_dir,
                    })
                    .collect();
                win.set_detail_file_items(ModelRc::new(VecModel::from(views)));
                if !full_text.is_empty() {
                    if let Ok(g) = global_media_cache().lock() {
                        if let Some(mc) = g.as_ref() {
                            if let Ok(mut cache) = mc.lock() {
                                let _ = cache.request_file_probe(item.id, full_text.clone());
                            }
                        }
                    }
                }
            } else {
                win.set_detail_file_items(ModelRc::new(VecModel::from(Vec::<DetailFileItemView>::new())));
            }
        }
    }
}

fn trigger_host_query() {
    if crate::trash_ops::dispatch_query_if_trash_mode() { return; }
    let payload = with_state(|st| {
        st.latest_query_seq = st.latest_query_seq.wrapping_add(1).max(1);
        let exclude_pinned =
            st.filter_kind != "pinned" && st.settings.hide_pinned_in_other_categories;
        json!({
            "action": "query",
            "requestSeq": st.latest_query_seq,
            "query": st.search_query,
            "kind": st.filter_kind,
            "groupId": st.active_group_id,
            "excludePinned": exclude_pinned
        })
    });
    if let Some(p) = payload {
        emit_host_action(p);
    }
}

fn attach_was_focused_flag(action: &mut serde_json::Value, was_focused: bool) {
    if let Some(obj) = action.as_object_mut() {
        obj.insert("wasFocused".to_string(), json!(was_focused));
    }
}

/// 两阶段零竞态粘贴派发（Issue #153 & 获焦态 Enter 延迟/抢跑根治）：
/// 1. hide_after=true 时，先持 ScopedLocalHideGuard 屏蔽 ShowWindow(SW_HIDE) 触发的伪 windowDeactivated，
///    再以 0.1ms hide_hwnd_fast_release_foreground 解除 Windows 前景锁并瞬间归还前台；
/// 2. 携带真实 wasFocused 标记立即 emit_host_action 投递 pasteItem/pasteItemsBatch（不等重型 win.hide/SWP_FRAMECHANGED）；
/// 3. 在同一 ScopedLocalHideGuard 保护下补齐 Slint 状态复位、win.hide() 与 force_hide_hwnd 收尾清理。
fn dispatch_host_paste_action(hide_after: bool, auto_paste: bool, mut action: serde_json::Value) {
    if let Some(w) = clone_window() {
        if hide_after {
            let _hide_guard = ScopedLocalHideGuard::enter();
            RUNTIME_VISIBLE.store(false, Ordering::Release);
            let was_focused = extract_win32_hwnd(w.window())
                .map(hide_hwnd_fast_release_foreground)
                .unwrap_or(false);
            attach_was_focused_flag(&mut action, was_focused);
            emit_host_action(action);
            finish_local_hide_cleanup(&w);
            return;
        }
        let was_focused = if let Some(hwnd) = extract_win32_hwnd(w.window()) {
            if auto_paste {
                let fg = allow_foreground_handoff_if_active(hwnd);
                set_no_activate_mode(hwnd, true);
                fg
            } else {
                is_hwnd_foreground(hwnd)
            }
        } else {
            false
        };
        attach_was_focused_flag(&mut action, was_focused);
        emit_host_action(action);
        return;
    }
    attach_was_focused_flag(&mut action, false);
    emit_host_action(action);
}

fn resolve_effective_plain_text(item_kind: &str, plain_override: Option<bool>, plain_text_by_default: bool) -> bool {
    if item_kind == "image" {
        return false;
    }
    if let Some(explicit_plain) = plain_override {
        return explicit_plain;
    }
    if item_kind == "files" {
        return false;
    }
    plain_text_by_default
}

fn activate_item_index(idx: usize, plain_override: Option<bool>, auto_paste_override: Option<bool>) {
    let plan = with_state(|st| {
        let inner = st.list_model.inner.borrow();
        let item = inner.items.get(idx)?;
        let plain = resolve_effective_plain_text(&item.kind, plain_override, st.settings.plain_text_by_default);
        let auto_paste = auto_paste_override.unwrap_or(st.settings.auto_paste);
        let hide_after = st.settings.hide_on_paste && !st.window_state.pinned;
        Some((
            hide_after,
            auto_paste,
            json!({
                "action": "pasteItem",
                "id": item.id,
                "plainTextOnly": plain,
                "autoPaste": auto_paste,
                "hideAfter": hide_after
            }),
        ))
    })
    .flatten();
    if let Some((hide_after, auto_paste, a)) = plan {
        dispatch_host_paste_action(hide_after, auto_paste, a);
    }
}

pub(crate) fn clear_multi_selection_state(win: &ClipboardPopupWindow) {
    let locale = with_state(|st| {
        let had_any = st.multi_select_mode
            || !st.list_model.inner.borrow().selection.selected_ids.is_empty();
        st.multi_select_mode = false;
        {
            let mut inner = st.list_model.inner.borrow_mut();
            inner.selection.selected_ids.clear();
            inner.selection.shift_base_ids = None;
        }
        if had_any {
            st.list_model.notify_all_rows_changed();
        }
        st.locale.clone()
    });
    win.set_multi_select_mode(false);
    if let Some(loc) = locale {
        sync_selection_bar_to_window(win, &loc, 0);
    }
}

fn finish_drag_ui_state() {
    let changed_row = with_state(|st| {
        let mut inner = st.list_model.inner.borrow_mut();
        let prev = inner.dragging_item_id;
        inner.dragging_item_id = 0;
        if prev != 0 {
            inner.items.iter().position(|i| i.id == prev)
        } else {
            None
        }
    })
    .flatten();
    if let Some(pos) = changed_row {
        with_state(|st| st.list_model.notify_row_changed(pos));
    }
    if let Some(w) = clone_window() {
        w.set_dragging_card(false);
        restore_root_focus_if_interactive(&w);
    }
    // 80ms 后自动清理单次点击抑制标记，避免拖拽后 clicked 未派发造成下一次单击被永久吞掉
    let timer = Timer::default();
    timer.start(TimerMode::SingleShot, Duration::from_millis(80), move || {
        with_state(|st| {
            st.suppress_next_click_item_id = 0;
        });
    });
    with_state(|st| {
        st.suppress_click_timer = Some(timer);
    });
}

fn copy_item_only_keep_open(idx: usize) {
    let plan = with_state(|st| {
        let inner = st.list_model.inner.borrow();
        let item = inner.items.get(idx)?;
        let plain = resolve_effective_plain_text(&item.kind, None, st.settings.plain_text_by_default);
        Some((
            json!({
                "action": "pasteItem",
                "id": item.id,
                "plainTextOnly": plain,
                "autoPaste": false,
                "hideAfter": false
            }),
            st.locale.tr("copiedToast"),
        ))
    })
    .flatten();
    if let Some((action, toast_msg)) = plan {
        emit_host_action(action);
        if let Some(w) = clone_window() {
            show_transient_toast(&w, toast_msg);
        }
    }
}

fn finish_local_hide_cleanup(win: &ClipboardPopupWindow) {
    win.set_ctx_menu_open(false);
    win.set_group_picker_mode(0);
    win.set_clear_history_confirm(false);
    crate::trash_ops::reset_on_hide(win);
    crate::pin_order::reset_pin_drag_state(win);
    win.set_detail_is_editing(false);
    win.set_creating_group(false);
    win.set_renaming_group_id(SharedString::default());
    win.set_editing_note_item_id(SharedString::default());
    win.set_list_is_scrolling(false);
    win.set_dragging_card(false);
    win.set_tooltip_text(SharedString::default());
    win.set_window_focused(false);
    win.set_ime_composing(false);
    win32_host::reset_wheel_cursor_throttle();
    let _ = win.hide();
    if let Some(hwnd) = extract_win32_hwnd(win.window()) {
        force_hide_hwnd(hwnd, false);
    }
    with_state(|st| {
        st.detail_texts.clear();
        st.last_reported_preview_image_id = 0;
        st.suppress_next_click_item_id = 0;
        st.search_debounce_timer = None;
        st.clear_confirm_timer = None;
        st.scroll_idle_timer = None;
        let _ = st.hover_preview.reset_and_take_was_open();
        st.group_wheel_acc.reset();
        st.list_model.inner.borrow_mut().dragging_item_id = 0;
    });
}

fn overlay_blocks_hover_preview() -> bool {
    clone_window()
        .map(|w| crate::hover_preview::is_hover_preview_blocked_by_overlay(
            w.get_ctx_menu_open(), w.get_group_picker_mode(), !w.get_editing_note_item_id().is_empty(),
        ))
        .unwrap_or(false)
}

fn cancel_hover_preview_now() {
    if with_state(|st| st.hover_preview.reset_and_take_was_open()).unwrap_or(false) {
        emit_host_action(crate::hover_preview::build_hover_hide_payload());
    }
}

fn perform_local_hide(win: &ClipboardPopupWindow, notify_host: bool) {
    let _hide_guard = ScopedLocalHideGuard::enter();
    RUNTIME_VISIBLE.store(false, Ordering::Release);
    if let Some(hwnd) = extract_win32_hwnd(win.window()) {
        let _ = hide_hwnd_fast_release_foreground(hwnd);
    }
    finish_local_hide_cleanup(win);
    if notify_host {
        let epoch = CURRENT_SHOW_EPOCH.load(Ordering::Acquire);
        emit_host_action(json!({"action": "hideWindow", "showEpoch": epoch}));
    }
}

fn sync_all_state_to_window(win: &ClipboardPopupWindow) {
    let snapshot = with_state(|st| {
        let show_toggle = st.filter_kind != "pinned"
            && (st.settings.hide_pinned_in_other_categories || st.pinned_count > 0);
        let has_clearable = st.total_count > st.pinned_count;
        let list_density = resolve_effective_list_density(&st.settings, &st.filter_kind);
        (
            st.search_query.clone(),
            st.filter_kind.clone(),
            st.settings.single_click_paste,
            list_density,
            st.settings.remember_density_per_category,
            st.density_scope_hint_visible && should_show_density_scope_hint(&st.settings),
            st.settings.show_preview_pane,
            st.settings.minimal_mode,
            st.settings.hide_pinned_in_other_categories,
            show_toggle,
            has_clearable,
            st.multi_select_mode,
            st.merge_sep_index,
            st.window_state.clone(),
        )
    });
    if let Some((
        search_query,
        filter_kind,
        single_click_paste,
        list_density,
        remember_density_per_category,
        density_scope_hint_visible,
        show_preview_pane,
        minimal_mode,
        hide_pinned_active,
        show_toggle,
        has_clearable,
        multi_select_mode,
        merge_sep_index,
        ws,
    )) = snapshot
    {
        win.set_search_query(SharedString::from(search_query));
        win.set_filter_kind(SharedString::from(filter_kind));
        win.set_single_click_paste(single_click_paste);
        win.set_list_density(SharedString::from(list_density));
        win.set_remember_density_per_category(remember_density_per_category);
        win.set_density_scope_hint_visible(density_scope_hint_visible);
        win.set_show_preview_pane(show_preview_pane);
        win.set_minimal_mode(minimal_mode);
        win.set_hide_pinned_active(hide_pinned_active);
        win.set_show_hide_pinned_toggle(show_toggle);
        win.set_has_clearable_items(has_clearable);
        if !has_clearable {
            win.set_clear_history_confirm(false);
        }
        win.set_multi_select_mode(multi_select_mode);
        win.set_merge_sep_index(merge_sep_index);
        win.set_is_pinned(ws.pinned);
        win.set_is_maximized(ws.maximized);
        win.set_fixed_locked(ws.fixed_locked);
        win.set_bounds_locked(ws.lock_bounds);
        win.set_size_locked(ws.size_locked);
    }
    apply_i18n_and_theme_to_window(win);
    crate::pin_order::sync_can_reorder_pinned(win);
    sync_groups_to_window(win);
    sync_detail_pane_to_window(win);
}

fn activate_selected_or_batch(plain_override: Option<bool>) {
    let result = with_state(|st| {
        let mut inner = st.list_model.inner.borrow_mut();
        if inner.selection.selected_ids.len() >= 2 {
            let sep = match st.merge_sep_index {
                1 => "\n\n",
                2 => " ",
                _ => "\n",
            };
            let hide_after = st.settings.hide_on_paste && !st.window_state.pinned;
            let auto_paste = st.settings.auto_paste;
            return Some((
                true,
                hide_after,
                auto_paste,
                json!({
                    "action": "pasteItemsBatch",
                    "ids": inner.selection.selected_ids,
                    "separator": sep,
                    "autoPaste": auto_paste,
                    "hideAfter": hide_after
                }),
            ));
        }
        let clamped_idx = resolve_clamped_active_index(inner.selection.active_index, inner.items.len())?;
        if inner.selection.active_index != clamped_idx {
            inner.selection.active_index = clamped_idx;
            inner.selection.anchor_id = Some(inner.items[clamped_idx].id);
        }
        let item = inner.items.get(clamped_idx)?;
        let plain = resolve_effective_plain_text(&item.kind, plain_override, st.settings.plain_text_by_default);
        let hide_after = st.settings.hide_on_paste && !st.window_state.pinned;
        let auto_paste = st.settings.auto_paste;
        Some((
            false,
            hide_after,
            auto_paste,
            json!({
                "action": "pasteItem",
                "id": item.id,
                "plainTextOnly": plain,
                "autoPaste": auto_paste,
                "hideAfter": hide_after
            }),
        ))
    })
    .flatten();
    if let Some((was_batch, hide_after, auto_paste, a)) = result {
        if was_batch {
            if let Some(w) = clone_window() {
                clear_multi_selection_state(&w);
            }
        }
        dispatch_host_paste_action(hide_after, auto_paste, a);
    }
}

pub(crate) fn show_transient_toast(win: &ClipboardPopupWindow, text: String) {
    win.set_toast_text(SharedString::from(text));
    let weak = win.as_weak();
    let timer = Timer::default();
    timer.start(TimerMode::SingleShot, Duration::from_millis(1800), move || {
        if let Some(w) = weak.upgrade() {
            w.set_toast_text(SharedString::default());
        }
    });
    with_state(|st| {
        st.toast_timer = Some(timer);
    });
}

fn wire_window_callbacks(win: &ClipboardPopupWindow) {
    let model = with_state(|st| st.list_model.clone()).unwrap();
    win.set_items(ModelRc::from(model));

    // 1. 窗口控制与拖拽/8向缩放
    win.on_request_interactive_focus(|| {
        if let Some(w) = clone_window() {
            if let Some(hwnd) = extract_win32_hwnd(w.window()) {
                activate_window_for_typing(hwnd);
            }
        }
        emit_host_action(json!({"action": "requestFocus"}));
    });

    win.on_drag_move_requested(|| {
        let locked = with_state(|st| st.window_state.lock_bounds).unwrap_or(false);
        if locked {
            return;
        }
        if let Some(w) = clone_window() {
            if let Some(hwnd) = extract_win32_hwnd(w.window()) {
                begin_window_drag_move(hwnd);
            }
        }
    });

    win.on_drag_resize_requested(|dir_code| {
        let locked = with_state(|st| {
            st.window_state.lock_bounds || st.window_state.size_locked || st.window_state.maximized
        })
            .unwrap_or(false);
        if locked {
            return;
        }
        if let Some(w) = clone_window() {
            if let Some(hwnd) = extract_win32_hwnd(w.window()) {
                begin_window_drag_resize(hwnd, dir_code);
            }
        }
    });

    win.on_grab_hover_changed(|hovering, pressed| {
        if let Some(w) = clone_window() {
            if let Some(hwnd) = extract_win32_hwnd(w.window()) {
                notify_grab_hover_state(hwnd, hovering, pressed);
            }
        }
    });

    win.on_toggle_fixed_placement(|| {
        with_state(|st| {
            st.pending_fixed_toast = true;
        });
        emit_host_action(json!({"action": "toggleFixedPlacement"}));
    });

    win.on_toggle_window_pin(|| {
        let next = with_state(|st| !st.window_state.pinned).unwrap_or(true);
        emit_host_action(json!({"action": "setWindowPinned", "pinned": next}));
    });

    win.on_toggle_maximize(|| {
        emit_host_action(json!({"action": "toggleMaximize"}));
    });

    win.on_close_window(|| {
        if let Some(w) = clone_window() {
            perform_local_hide(&w, true);
        } else {
            let epoch = CURRENT_SHOW_EPOCH.load(Ordering::Acquire);
            emit_host_action(json!({"action": "hideWindow", "showEpoch": epoch}));
        }
    });

    win.on_toggle_preview_pane(|| {
        cancel_hover_preview_now();
        let next_state = with_state(|st| {
            // 若当前处于简洁模式，点预览按钮直接退出简洁模式并打开预览面板；否则正常翻转预览显示开关
            if st.settings.minimal_mode {
                st.settings.minimal_mode = false;
                st.settings.show_preview_pane = true;
            } else {
                st.settings.show_preview_pane = !st.settings.show_preview_pane;
            }
            (st.settings.show_preview_pane, st.settings.minimal_mode)
        });
        if let Some((show_preview, minimal)) = next_state {
            if let Some(w) = clone_window() {
                w.set_show_preview_pane(show_preview);
                w.set_minimal_mode(minimal);
            }
            emit_host_action(json!({"action": "setShowPreviewPane", "show": show_preview}));
        }
    });

    win.on_toggle_minimal_mode(|| {
        cancel_hover_preview_now();
        let next_minimal = with_state(|st| {
            st.settings.minimal_mode = !st.settings.minimal_mode;
            st.settings.minimal_mode
        });
        if let Some(minimal) = next_minimal {
            if let Some(w) = clone_window() {
                w.set_minimal_mode(minimal);
            }
            emit_host_action(json!({"action": "setMinimalMode", "minimal": minimal}));
        }
    });

    win.on_clear_history_clicked(|| {
        let Some(w) = clone_window() else { return };
        if !w.get_clear_history_confirm() {
            let has_clearable =
                with_state(|st| st.total_count > st.pinned_count).unwrap_or(false);
            if !has_clearable {
                return;
            }
            w.set_clear_history_confirm(true);
            let weak = w.as_weak();
            let timer = Timer::default();
            timer.start(TimerMode::SingleShot, Duration::from_millis(3000), move || {
                if let Some(win_up) = weak.upgrade() {
                    win_up.set_clear_history_confirm(false);
                }
                with_state(|st| {
                    st.clear_confirm_timer = None;
                });
            });
            with_state(|st| {
                st.clear_confirm_timer = Some(timer);
            });
            return;
        }
        w.set_clear_history_confirm(false);
        let toast_msg = with_state(|st| {
            st.clear_confirm_timer = None;
            (st.settings.trash_retention_days == 0).then(|| st.locale.tr("historyClearedToast"))
        }).flatten();
        emit_host_action(json!({"action": "clearHistory", "keepPinned": true}));
        if let Some(msg) = toast_msg { show_transient_toast(&w, msg); }
    });

    win.on_split_ratio_changed(|ratio| {
        emit_host_action(json!({"action": "splitRatioChanged", "ratio": ratio}));
    });

    // 2. 搜索与分类过滤（40ms 柔和防抖，清空立即响应，杜绝每键一次全库线程风暴）
    win.on_search_changed(|text| {
        let q = text.to_string();
        let immediate = q.is_empty();
        with_state(|st| {
            st.search_query = q;
            if immediate {
                st.search_debounce_timer = None;
            }
        });
        if immediate {
            trigger_host_query();
        } else {
            let timer = Timer::default();
            timer.start(TimerMode::SingleShot, Duration::from_millis(40), move || {
                trigger_host_query();
            });
            with_state(|st| {
                st.search_debounce_timer = Some(timer);
            });
        }
    });

    win.on_select_filter(|kind| {
        let k = kind.to_string();
        let snapshot = with_state(|st| {
            let prev_density = resolve_effective_list_density(&st.settings, &st.filter_kind);
            st.trash.trash_mode = false;
            st.list_model.inner.borrow_mut().trash_mode = false;
            st.list_model.inner.borrow_mut().selection.active_index = 0;
            st.filter_kind = k.clone();
            let show_toggle = k != "pinned"
                && (st.settings.hide_pinned_in_other_categories || st.pinned_count > 0);
            let next_density = resolve_effective_list_density(&st.settings, &st.filter_kind);
            (show_toggle, prev_density != next_density, next_density)
        });
        if let Some((show_toggle, density_changed, next_density)) = snapshot {
            if let Some(w) = clone_window() {
                w.set_trash_mode(false);
                w.set_filter_kind(kind);
                w.set_show_hide_pinned_toggle(show_toggle);
                if density_changed {
                    w.set_list_density(SharedString::from(next_density));
                }
                w.invoke_scroll_list_to_row(0);
                restore_root_focus_if_interactive(&w);
            }
        }
        trigger_host_query();
    });

    win.on_toggle_hide_pinned(|| {
        let next = with_state(|st| {
            st.settings.hide_pinned_in_other_categories = !st.settings.hide_pinned_in_other_categories;
            st.settings.hide_pinned_in_other_categories
        })
        .unwrap_or(false);
        if let Some(w) = clone_window() {
            w.set_hide_pinned_active(next);
            restore_root_focus_if_interactive(&w);
        }
        emit_host_action(json!({"action": "updateHidePinned", "hidePinned": next}));
        trigger_host_query();
    });

    win.on_toggle_queue_record(|| {
        emit_host_action(json!({"action": "queueToggleRecord", "hideAfter": false}));
    });

    win.on_toggle_multi_select(|| {
        let (next_mode, locale) = match with_state(|st| {
            st.multi_select_mode = !st.multi_select_mode;
            if !st.multi_select_mode {
                let prev_ids: Vec<usize> = {
                    let mut inner = st.list_model.inner.borrow_mut();
                    let s: std::collections::HashSet<u64> =
                        inner.selection.selected_ids.drain(..).collect();
                    inner
                        .items
                        .iter()
                        .enumerate()
                        .filter(|(_, it)| s.contains(&it.id))
                        .map(|(i, _)| i)
                        .collect()
                };
                st.list_model.notify_rows_changed(&prev_ids);
            }
            (st.multi_select_mode, st.locale.clone())
        }) {
            Some(v) => v,
            None => return,
        };
        if let Some(w) = clone_window() {
            w.set_multi_select_mode(next_mode);
            if !next_mode {
                sync_selection_bar_to_window(&w, &locale, 0);
            }
            restore_root_focus_if_interactive(&w);
        }
    });

    win.on_cycle_list_density(|| {
        let Some((next, active_idx, category_opt, show_hint)) = with_state(|st| {
            let show_hint = should_show_density_scope_hint(&st.settings);
            let (next, cat) = cycle_list_density_for_state(&mut st.settings, &st.filter_kind);
            if show_hint {
                st.density_scope_hint_visible = true;
            }
            let idx = st.list_model.inner.borrow().selection.active_index;
            (next, idx, cat, show_hint)
        }) else {
            return;
        };
        if let Some(w) = clone_window() {
            w.set_list_density(SharedString::from(next));
            if show_hint {
                w.set_density_scope_hint_visible(true);
            }
            w.invoke_scroll_list_to_row(active_idx as i32);
            restore_root_focus_if_interactive(&w);
        }
        if let Some(cat) = category_opt {
            emit_host_action(json!({"action": "setListDensity", "density": next, "category": cat}));
        } else {
            emit_host_action(json!({"action": "setListDensity", "density": next}));
        }
    });

    let wire_density_scope_decision = |enable_per_category: bool| {
        let Some((enabled, cat_density)) = with_state(|st| {
            st.density_scope_hint_visible = false;
            apply_density_scope_hint_decision(&mut st.settings, &st.filter_kind, enable_per_category)
        }) else {
            return;
        };
        if let Some(w) = clone_window() {
            w.set_density_scope_hint_visible(false);
            w.set_remember_density_per_category(enabled);
            restore_root_focus_if_interactive(&w);
        }
        if let Some((cat, density)) = cat_density {
            emit_host_action(json!({
                "action": "resolveDensityScopeHint",
                "enablePerCategory": true,
                "category": cat,
                "density": density
            }));
        } else {
            emit_host_action(json!({
                "action": "resolveDensityScopeHint",
                "enablePerCategory": enabled
            }));
        }
    };
    win.on_density_scope_hint_enable(move || wire_density_scope_decision(true));
    win.on_density_scope_hint_keep(move || wire_density_scope_decision(false));

    // 3. 分组管理
    win.on_select_group(|gid| {
        select_group_by_id(gid.to_string());
        if let Some(w) = clone_window() {
            restore_root_focus_if_interactive(&w);
        }
    });

    win.on_group_bar_wheel_scroll(|delta_y| {
        run_ui_callback_guarded(|| {
            let blocked = clone_window()
                .map(|w| {
                    w.get_detail_is_editing()
                        || w.get_creating_group()
                        || !w.get_renaming_group_id().is_empty()
                        || w.get_group_picker_mode() != 0
                })
                .unwrap_or(true);
            if blocked {
                return;
            }
            let step = with_state(|st| {
                if st.groups.is_empty() {
                    return None;
                }
                st.group_wheel_acc.consume_delta(delta_y, Instant::now())
            })
            .flatten();
            if let Some(s) = step {
                cycle_group(s);
            }
        });
    });

    win.on_create_group_submit(|name| {
        run_ui_callback_guarded(|| {
            win32_host::mark_enter_handled_by_slint();
            let trimmed = name.trim().to_string();
            if let Some(w) = clone_window() {
                w.set_creating_group(false);
                w.set_new_group_draft(SharedString::default());
                restore_root_focus_if_interactive(&w);
            }
            if !trimmed.is_empty() {
                emit_host_action(json!({"action": "createGroup", "name": trimmed}));
            }
        });
    });

    win.on_rename_group_submit(|gid, name| {
        run_ui_callback_guarded(|| {
            win32_host::mark_enter_handled_by_slint();
            let trimmed = name.trim().to_string();
            if let Some(w) = clone_window() {
                w.set_renaming_group_id(SharedString::default());
                w.set_rename_group_draft(SharedString::default());
                restore_root_focus_if_interactive(&w);
            }
            if !trimmed.is_empty() {
                emit_host_action(json!({"action": "renameGroup", "id": gid.as_str(), "name": trimmed}));
            }
        });
    });

    win.on_delete_group_clicked(|gid| {
        run_ui_callback_guarded(|| {
            let g = gid.to_string();
            with_state(|st| {
                if st.active_group_id == g {
                    st.active_group_id.clear();
                }
            });
            if let Some(w) = clone_window() {
                restore_root_focus_if_interactive(&w);
            }
            emit_host_action(json!({"action": "deleteGroup", "id": g}));
        });
    });

    win.on_assign_group_picked(|mode, gid| {
        run_ui_callback_guarded(|| {
            // 严守单层借用铁律：必须在进入 with_state() 之前完成窗口属性读取，杜绝 UI_STATE 重入 RefCell panic (#119)
            let window_ctx_row = if mode == 3 {
                clone_window().map(|w| w.get_ctx_menu_row()).unwrap_or(-1)
            } else {
                -1
            };
            let ids: Vec<u64> = with_state(|st| {
                let effective_ctx_row = if window_ctx_row >= 0 {
                    window_ctx_row
                } else {
                    st.ctx_menu_row
                };
                let inner = st.list_model.inner.borrow();
                resolve_assign_group_item_ids(&inner, mode, effective_ctx_row)
            })
            .unwrap_or_default();
            if let Some(w) = clone_window() {
                restore_root_focus_if_interactive(&w);
            }
            if !ids.is_empty() {
                emit_host_action(json!({"action": "setItemsGroup", "ids": ids, "groupId": gid.as_str()}));
            }
        });
    });

    // 4. 粘贴队列完整控制（含上一步 + 队列项移动）
    win.on_queue_paste_next(|| {
        let hide_after = with_state(|st| !st.window_state.pinned).unwrap_or(true);
        dispatch_host_paste_action(
            hide_after,
            true,
            json!({"action": "queuePasteNext", "hideAfter": hide_after}),
        );
    });
    win.on_queue_toggle_autofill(|| {
        let stopping = with_state(|st| st.queue_state.auto_filling).unwrap_or(false);
        let hide_after = with_state(|st| !st.window_state.pinned).unwrap_or(true);
        let payload = json!({
            "action": if stopping { "queueStopAutoFill" } else { "queueAutoFillTab" },
            "hideAfter": hide_after
        });
        if !stopping {
            dispatch_host_paste_action(hide_after, true, payload);
        } else {
            emit_host_action(payload);
        }
    });
    win.on_queue_step_back(|| {
        emit_host_action(json!({"action": "queueStepBack"}));
    });
    win.on_queue_skip_next(|| {
        emit_host_action(json!({"action": "queueSkipNext"}));
    });
    win.on_queue_toggle_loop(|| {
        let next = with_state(|st| !st.queue_state.loop_mode).unwrap_or(false);
        emit_host_action(json!({"action": "queueSetLoopMode", "loopMode": next}));
    });
    win.on_queue_clear(|| {
        emit_host_action(json!({"action": "queueClear"}));
    });
    win.on_queue_jump_to(|idx| {
        emit_host_action(json!({"action": "queueJumpTo", "index": idx.max(0)}));
    });
    win.on_queue_remove_item(|qid| {
        if let Ok(id) = qid.as_str().parse::<u64>() {
            emit_host_action(json!({"action": "queueRemoveItem", "queueItemId": id}));
        }
    });
    win.on_queue_move_item(|from_idx, to_idx| {
        if from_idx >= 0 && to_idx >= 0 {
            emit_host_action(json!({
                "action": "queueMoveItem",
                "fromIndex": from_idx,
                "toIndex": to_idx
            }));
        }
    });

    // 5. 批量多选栏
    win.on_batch_select_all(|| {
        let (cnt, locale) = match with_state(|st| {
            let cnt = {
                let mut inner = st.list_model.inner.borrow_mut();
                let ordered: Vec<u64> = inner.items.iter().map(|i| i.id).collect();
                inner.selection = apply_select_all(&inner.selection, &ordered);
                inner.selection.selected_ids.len()
            };
            st.list_model.notify_all_rows_changed();
            (cnt, st.locale.clone())
        }) {
            Some(v) => v,
            None => return,
        };
        if let Some(w) = clone_window() {
            sync_selection_bar_to_window(&w, &locale, cnt);
        }
    });

    win.on_batch_clear_selection(|| {
        if let Some(w) = clone_window() {
            clear_multi_selection_state(&w);
        }
    });

    win.on_batch_enqueue_queue(|| {
        let payload = with_state(|st| {
            let ids = st.list_model.inner.borrow().selection.selected_ids.clone();
            if ids.is_empty() {
                return None;
            }
            let hide_after = !st.window_state.pinned;
            Some(json!({
                "action": "queueEnqueueIds",
                "ids": ids,
                "append": false,
                "hideAfter": hide_after
            }))
        })
        .flatten();
        if let Some(p) = payload {
            if let Some(w) = clone_window() {
                clear_multi_selection_state(&w);
            }
            emit_host_action(p);
        }
    });

    win.on_batch_cycle_separator(|| {
        let next = with_state(|st| {
            st.merge_sep_index = (st.merge_sep_index + 1) % 3;
            st.merge_sep_index
        })
        .unwrap_or(0);
        if let Some(w) = clone_window() {
            w.set_merge_sep_index(next);
        }
    });

    win.on_batch_merge_paste(|| {
        activate_selected_or_batch(None);
    });

    win.on_batch_delete(|| {
        let ids = with_state(|st| st.list_model.inner.borrow().selection.selected_ids.clone())
            .unwrap_or_default();
        if !ids.is_empty() {
            if let Some(w) = clone_window() {
                clear_multi_selection_state(&w);
            }
            emit_host_action(json!({"action": "deleteItems", "ids": ids, "skipPinned": false}));
        }
    });

    // 6. 列表项交互（多选、单击/双击、6px 原生同线程拖拽、双击微晃防误拖、右键菜单）
    win.on_card_pointer_down(|row_idx| {
        if row_idx < 0 {
            return;
        }
        let idx = row_idx as usize;
        let ctrl = is_ctrl_pressed();
        let shift = is_shift_pressed();
        let result = with_state(|st| {
            let multi_mode = st.multi_select_mode;
            let (changed_rows, sel_cnt, handled_multi, item_id) = {
                let mut inner = st.list_model.inner.borrow_mut();
                let Some(item) = inner.items.get(idx) else {
                    return None;
                };
                let item_id = item.id;
                let ordered: Vec<u64> = inner.items.iter().map(|i| i.id).collect();
                if ctrl || shift || multi_mode {
                    let prev_sel = inner.selection.clone();
                    inner.selection = apply_item_click_selection(
                        &prev_sel,
                        &ordered,
                        idx,
                        ClickModifiers {
                            ctrl,
                            shift,
                            toggle_mode: multi_mode,
                        },
                    );
                    let sel_cnt = inner.selection.selected_ids.len();
                    (Vec::new(), sel_cnt, true, item_id)
                } else {
                    let prev_active = inner.selection.active_index;
                    let had_multi = !inner.selection.selected_ids.is_empty();
                    inner.selection = apply_item_click_selection(
                        &inner.selection,
                        &ordered,
                        idx,
                        ClickModifiers::default(),
                    );
                    let mut rows = vec![prev_active, idx];
                    if had_multi {
                        rows.clear();
                    }
                    (rows, 0, false, item_id)
                }
            };
            if handled_multi {
                st.suppress_next_click_item_id = item_id;
                st.list_model.notify_all_rows_changed();
            } else if changed_rows.is_empty() {
                st.list_model.notify_all_rows_changed();
            } else {
                st.list_model.notify_rows_changed(&changed_rows);
            }
            Some((sel_cnt, st.locale.clone(), st.settings.single_click_paste))
        })
        .flatten();

        if let Some((sel_cnt, locale, single_click_paste)) = result {
            if let Some(w) = clone_window() {
                w.set_detail_is_editing(false);
                sync_selection_bar_to_window(&w, &locale, sel_cnt);
                sync_detail_pane_to_window(&w);
                if !single_click_paste {
                    restore_root_focus_if_interactive(&w);
                }
            }
        }
    });

    win.on_card_clicked(|row_idx| {
        cancel_hover_preview_now();
        if row_idx < 0 {
            return;
        }
        let idx = row_idx as usize;
        let should_single_paste = with_state(|st| {
            let inner = st.list_model.inner.borrow();
            let item = inner.items.get(idx)?;
            let id = item.id;
            let now = Instant::now();
            let is_second_tap = st.last_click_item_id == id
                && st
                    .last_click_instant
                    .map(|t| now.duration_since(t) < Duration::from_millis(450))
                    .unwrap_or(false);
            st.last_click_item_id = id;
            st.last_click_instant = Some(now);

            if st.suppress_next_click_item_id == id {
                st.suppress_next_click_item_id = 0;
                return Some(false);
            }
            if !st.trash.trash_mode
                && st.settings.single_click_paste
                && !is_second_tap
                && !st.multi_select_mode
                && inner.selection.selected_ids.is_empty()
            {
                return Some(true);
            }
            Some(false)
        })
        .flatten()
        .unwrap_or(false);

        if should_single_paste {
            activate_item_index(idx, None, None);
        } else if let Some(w) = clone_window() {
            restore_root_focus_if_interactive(&w);
        }
    });

    win.on_list_scrolled(|first_row| {
        cancel_hover_preview_now();
        if let Some(w) = clone_window() {
            if !w.get_list_is_scrolling() {
                w.set_list_is_scrolling(true);
            }
            let weak = w.as_weak();
            let timer = Timer::default();
            timer.start(TimerMode::SingleShot, Duration::from_millis(SCROLL_FREEZE_DEBOUNCE_MS), move || {
                if let Some(w2) = weak.upgrade() {
                    w2.set_list_is_scrolling(false);
                }
            });
            with_state(|st| {
                st.scroll_idle_timer = Some(timer);
                let inner = st.list_model.inner.borrow();
                prefetch_thumbs_around(
                    inner.media.as_ref(),
                    &inner.items,
                    first_row.max(0) as usize,
                    inner.dpi_scale,
                    inner.ui_scale,
                );
            });
        }
    });

    win.on_card_hover_changed(|row_idx, hovered, anchor_y_dip| {
        use crate::hover_preview::{
            build_hover_hide_payload, build_hover_show_payload, hover_preview_allowed_for_settings,
            start_single_shot_timer, HoverEnterDecision, HOVER_PREVIEW_HIDE_GRACE_MS,
            HOVER_PREVIEW_OPEN_DELAY_MS,
        };
        if row_idx < 0 { return; }
        let idx = row_idx as usize;
        if hovered {
            // 单层借用铁律：进入 with_state 前直接从 Slint 唯一事实源读取真实浮层遮挡态，杜绝旧 ctx_menu_row 锁死预览
            let overlay_blocking = overlay_blocks_hover_preview();
            let decision = with_state(|st| {
                let inner = st.list_model.inner.borrow();
                st.hover_preview.plan_hover_enter(&st.settings, overlay_blocking, inner.dragging_item_id != 0, inner.items.get(idx))
            }).unwrap_or(HoverEnterDecision::Ignore);
            match decision {
                HoverEnterDecision::Ignore => {}
                HoverEnterDecision::HideExisting => emit_host_action(build_hover_hide_payload()),
                HoverEnterDecision::ShowNow(id) => emit_host_action(build_hover_show_payload(id, anchor_y_dip)),
                HoverEnterDecision::ScheduleOpen(id) => {
                    let timer = start_single_shot_timer(HOVER_PREVIEW_OPEN_DELAY_MS, move || {
                        let blocked = overlay_blocks_hover_preview();
                        let ok = with_state(|st| {
                            st.hover_preview.open_timer = None;
                            if st.hover_preview.pending_id == id && !blocked && hover_preview_allowed_for_settings(&st.settings) && RUNTIME_VISIBLE.load(Ordering::Acquire) {
                                st.hover_preview.active_id = id;
                                true
                            } else { false }
                        }).unwrap_or(false);
                        if ok { emit_host_action(build_hover_show_payload(id, anchor_y_dip)); }
                    });
                    with_state(|st| { st.hover_preview.open_timer = Some(timer); });
                }
            }
        } else {
            let arm_hide = with_state(|st| {
                let id = st.list_model.inner.borrow().items.get(idx).map(|i| i.id).unwrap_or(0);
                st.hover_preview.plan_hover_leave(id)
            }).unwrap_or(false);
            if arm_hide {
                let timer = start_single_shot_timer(HOVER_PREVIEW_HIDE_GRACE_MS, move || {
                    let do_hide = with_state(|st| {
                        st.hover_preview.hide_timer = None;
                        if st.hover_preview.pending_id == 0 && st.hover_preview.active_id != 0 {
                            st.hover_preview.active_id = 0;
                            true
                        } else { false }
                    }).unwrap_or(false);
                    if do_hide { emit_host_action(build_hover_hide_payload()); }
                });
                with_state(|st| { st.hover_preview.hide_timer = Some(timer); });
            }
        }
    });

    win.on_card_double_clicked(|row_idx| {
        if row_idx < 0 { return; }
        let idx = row_idx as usize;
        if with_state(|st| st.trash.trash_mode).unwrap_or(false) { crate::trash_ops::restore_row(idx); return; }
        let skip = with_state(|st| {
            st.settings.single_click_paste || st.multi_select_mode || !st.list_model.inner.borrow().selection.selected_ids.is_empty()
        }).unwrap_or(false);
        if !skip { activate_item_index(idx, None, None); }
    });

    win.on_card_checkbox_clicked(|row_idx| {
        if row_idx < 0 {
            return;
        }
        let idx = row_idx as usize;
        let shift = is_shift_pressed();
        let res = with_state(|st| {
            let sel_cnt = {
                let mut inner = st.list_model.inner.borrow_mut();
                let ordered: Vec<u64> = inner.items.iter().map(|i| i.id).collect();
                inner.selection = apply_item_click_selection(
                    &inner.selection,
                    &ordered,
                    idx,
                    ClickModifiers {
                        ctrl: false,
                        shift,
                        toggle_mode: true,
                    },
                );
                inner.selection.selected_ids.len()
            };
            st.list_model.notify_all_rows_changed();
            (sel_cnt, st.locale.clone())
        });
        if let Some((sel_cnt, locale)) = res {
            if let Some(w) = clone_window() {
                sync_selection_bar_to_window(&w, &locale, sel_cnt);
                sync_detail_pane_to_window(&w);
                restore_root_focus_if_interactive(&w);
            }
        }
    });

    win.on_card_drag_start(|row_idx| -> bool {
        cancel_hover_preview_now();
        if row_idx < 0 {
            return false;
        }
        let Some(w) = clone_window() else { return false };
        if w.get_detail_is_editing() {
            return false;
        }
        let idx = row_idx as usize;
        let item_id = with_state(|st| {
            if st.multi_select_mode {
                return None;
            }
            let mut inner = st.list_model.inner.borrow_mut();
            if !inner.selection.selected_ids.is_empty() || inner.dragging_item_id != 0 {
                return None;
            }
            let item = inner.items.get(idx)?;
            let id = item.id;
            // 双击第二次轻晃不误触原生拖拽（对齐 ClipboardApp.test.tsx L611）
            if st.last_click_item_id == id
                && st
                    .last_click_instant
                    .map(|t| Instant::now().duration_since(t) < Duration::from_millis(380))
                    .unwrap_or(false)
            {
                return None;
            }
            inner.dragging_item_id = id;
            st.suppress_next_click_item_id = id;
            Some(id)
        })
        .flatten();

        if let Some(id) = item_id {
            with_state(|st| st.list_model.notify_row_changed(idx));
            w.set_dragging_card(true);
            let dispatched = extract_win32_hwnd(w.window())
                .map(|hwnd| request_begin_native_drag(hwnd, id))
                .unwrap_or(false);
            if !dispatched {
                finish_drag_ui_state();
            }
            return dispatched;
        }
        false
    });

    win.on_card_open_context_menu(|row_idx, gx, gy| {
        cancel_hover_preview_now();
        run_ui_callback_guarded(|| {
            if row_idx < 0 {
                return;
            }
            let idx = row_idx as usize;
            let info = with_state(|st| {
                st.ctx_menu_row = row_idx;
                let (meta, sync_selection) = {
                    let mut inner = st.list_model.inner.borrow_mut();
                    let Some(item) = inner.items.get(idx) else {
                        return None;
                    };
                    let item_id = item.id;
                    let meta = (item.has_rich_text, item.pinned, is_screen_pinnable_kind(&item.kind), item.kind == "image");
                    let mut changed_rows: Option<Vec<usize>> = None;
                    if !st.multi_select_mode && inner.selection.selected_ids.is_empty() && inner.selection.active_index != idx {
                        let prev = inner.selection.active_index;
                        inner.selection.active_index = idx;
                        inner.selection.anchor_id = Some(item_id);
                        changed_rows = Some(vec![prev, idx]);
                    }
                    (meta, changed_rows)
                };
                if let Some(rows) = sync_selection {
                    st.list_model.notify_rows_changed(&rows);
                    Some((meta, true))
                } else {
                    Some((meta, false))
                }
            })
            .flatten();
            if let (Some(((has_rich, pinned, can_pin_screen, is_image), sel_changed)), Some(w)) = (info, clone_window()) {
                if sel_changed {
                    sync_detail_pane_to_window(&w);
                }
                w.set_ctx_menu_row(row_idx);
                w.set_ctx_menu_has_rich(has_rich);
                w.set_ctx_menu_pinned(pinned);
                w.set_ctx_menu_can_pin_screen(can_pin_screen);
                w.set_ctx_menu_is_image(is_image);
                crate::pin_order::apply_context_menu_pin_order_flags(&w, idx);
                w.set_ctx_menu_x(gx);
                w.set_ctx_menu_y(gy);
                w.set_ctx_menu_open(true);
            }
        });
    });

    fn item_id_for_row(idx: usize, pinnable_only: bool) -> Option<u64> {
        with_state(|st| {
            st.list_model.inner.borrow().items.get(idx)
                .filter(|i| !pinnable_only || is_screen_pinnable_kind(&i.kind))
                .map(|i| i.id)
        }).flatten()
    }
    fn reannotate_image_for_row(idx: usize) {
        if let Some(id) = with_state(|st| resolve_image_item_id_for_row(&st.list_model.inner.borrow().items, idx)).flatten() {
            emit_edit_image_action(id);
        }
    }

    win.on_card_inline_action(|row_idx, act| {
        if row_idx < 0 { return; }
        let idx = row_idx as usize;
        if crate::trash_ops::handle_trash_row_action(idx, act.as_str()) { return; }
        match act.as_str() {
            "copy" => copy_item_only_keep_open(idx),
            "reannotate" => reannotate_image_for_row(idx),
            "pinItem" | "pinImage" => {
                if let Some(id) = item_id_for_row(idx, true) {
                    emit_host_action(json!({ "action": "pinItem", "id": id, "autoOcr": false, "autoTranslate": false }));
                }
            }
            "pin" => {
                if let Some(id) = item_id_for_row(idx, false) {
                    emit_host_action(json!({"action": "togglePin", "id": id}));
                }
            }
            "delete" => {
                if let Some(id) = item_id_for_row(idx, false) {
                    emit_host_action(json!({"action": "deleteItem", "id": id}));
                }
            }
            _ => {}
        }
    });

    win.on_ctx_action(|act| {
        run_ui_callback_guarded(|| {
            let row = clone_window().map(|w| w.get_ctx_menu_row()).unwrap_or(-1);
            if row < 0 { return; }
            let idx = row as usize;
            if crate::trash_ops::handle_trash_row_action(idx, act.as_str()) { return; }
            if crate::pin_order::handle_pin_order_ctx_action(idx, act.as_str()) { return; }
            match act.as_str() {
                "paste" => activate_item_index(idx, None, Some(true)),
                "pastePlain" => activate_item_index(idx, Some(true), Some(true)),
                "copy" => {
                    activate_item_index(idx, None, Some(false));
                    if let Some(w) = clone_window() {
                        restore_root_focus_if_interactive(&w);
                    }
                }
                "pinScreen" => {
                    if let Some(id) = item_id_for_row(idx, true) {
                        emit_host_action(json!({ "action": "pinItem", "id": id, "autoOcr": false, "autoTranslate": false }));
                    }
                }
                "reannotate" => reannotate_image_for_row(idx),
                "queue" => {
                    if let Some(id) = item_id_for_row(idx, false) {
                        emit_host_action(json!({ "action": "queueEnqueueIds", "ids": [id], "append": true, "hideAfter": false }));
                    }
                    if let Some(w) = clone_window() {
                        restore_root_focus_if_interactive(&w);
                    }
                }
                "editNote" => open_note_editor_for_row(idx),
                "pin" => {
                    if let Some(id) = item_id_for_row(idx, false) {
                        emit_host_action(json!({"action": "togglePin", "id": id}));
                    }
                    if let Some(w) = clone_window() {
                        restore_root_focus_if_interactive(&w);
                    }
                }
                "delete" => {
                    if let Some(id) = item_id_for_row(idx, false) {
                        emit_host_action(json!({"action": "deleteItem", "id": id}));
                    }
                    if let Some(w) = clone_window() {
                        restore_root_focus_if_interactive(&w);
                    }
                }
                _ => {}
            }
        });
    });

    // 7. 右侧详情区动作矩阵
    win.on_detail_paste(|plain| {
        if let Some(idx) = with_state(|st| st.list_model.inner.borrow().selection.active_index) {
            activate_item_index(idx, if plain { Some(true) } else { None }, Some(true));
        }
    });
    win.on_detail_copy_only(|| {
        if let Some(idx) = with_state(|st| st.list_model.inner.borrow().selection.active_index) {
            activate_item_index(idx, None, Some(false));
        }
    });
    win.on_detail_add_to_queue(|| {
        if let Some(id) = with_state(|st| {
            let inner = st.list_model.inner.borrow();
            inner.items.get(inner.selection.active_index).map(|i| i.id)
        })
        .flatten()
        {
            emit_host_action(json!({
                "action": "queueEnqueueIds",
                "ids": [id],
                "append": true,
                "hideAfter": false
            }));
        }
    });
    win.on_detail_split_lines_queue(|| {
        let payload = with_state(|st| {
            let inner = st.list_model.inner.borrow();
            let item = inner.items.get(inner.selection.active_index)?;
            let text = st
                .detail_texts
                .get(&item.id)
                .cloned()
                .or_else(|| item.text.clone())
                .unwrap_or_else(|| item.preview.clone());
            let hide_after = !st.window_state.pinned;
            Some(json!({
                "action": "queueEnqueueSplitLines",
                "id": item.id,
                "text": text,
                "append": false,
                "hideAfter": hide_after
            }))
        })
        .flatten();
        if let Some(p) = payload {
            emit_host_action(p);
        }
    });
    win.on_detail_start_edit(|| {
        let draft = with_state(|st| {
            let inner = st.list_model.inner.borrow();
            let item = inner.items.get(inner.selection.active_index)?;
            if item.kind == "image" || item.kind == "files" {
                return None;
            }
            Some(
                st.detail_texts
                    .get(&item.id)
                    .cloned()
                    .or_else(|| item.text.clone())
                    .unwrap_or_else(|| item.preview.clone()),
            )
        })
        .flatten();
        if let (Some(text), Some(w)) = (draft, clone_window()) {
            if let Some(hwnd) = extract_win32_hwnd(w.window()) {
                activate_window_for_typing(hwnd);
            }
            emit_host_action(json!({"action": "requestFocus"}));
            w.set_detail_edit_draft(SharedString::from(text));
            w.set_detail_is_editing(true);
            sync_detail_pane_to_window(&w);
        }
    });
    win.on_detail_save_edit(|new_text| {
        win32_host::mark_enter_handled_by_slint();
        let trimmed = new_text.to_string();
        if trimmed.trim().is_empty() {
            return;
        }
        let id = with_state(|st| {
            let inner = st.list_model.inner.borrow();
            let id = inner.items.get(inner.selection.active_index).map(|i| i.id)?;
            st.detail_texts.insert(id, trimmed.clone());
            Some(id)
        })
        .flatten();
        if let Some(w) = clone_window() {
            w.set_detail_is_editing(false);
            sync_detail_pane_to_window(&w);
            restore_root_focus_if_interactive(&w);
        }
        if let Some(id) = id {
            emit_host_action(json!({"action": "updateItemText", "id": id, "text": trimmed}));
        }
    });
    win.on_detail_cancel_edit(|| {
        if let Some(w) = clone_window() {
            w.set_detail_is_editing(false);
            sync_detail_pane_to_window(&w);
            restore_root_focus_if_interactive(&w);
        }
    });
    win.on_detail_pin_image(|auto_ocr, auto_translate| {
        if let Some(id) = with_state(|st| {
            let inner = st.list_model.inner.borrow();
            inner
                .items
                .get(inner.selection.active_index)
                .filter(|i| is_screen_pinnable_kind(&i.kind))
                .map(|i| i.id)
        })
        .flatten()
        {
            emit_host_action(json!({
                "action": "pinItem",
                "id": id,
                "autoOcr": auto_ocr,
                "autoTranslate": auto_translate
            }));
        }
    });
    let active_item_id = || with_state(|st| { let inner = st.list_model.inner.borrow(); inner.items.get(inner.selection.active_index).map(|i| i.id) }).flatten();
    win.on_detail_open_viewer(move || { if let Some(id) = active_item_id() { emit_host_action(json!({"action": "openImageViewer", "id": id})); } });
    win.on_detail_save_image_as(move || { if let Some(id) = active_item_id() { emit_host_action(json!({"action": "saveImageAs", "id": id})); } });
    win.on_detail_edit_image(move || { if let Some(id) = active_item_id() { emit_edit_image_action(id); } });
    win.on_detail_toggle_pin(|| {
        if let Some(id) = with_state(|st| {
            let inner = st.list_model.inner.borrow();
            inner.items.get(inner.selection.active_index).map(|i| i.id)
        })
        .flatten()
        {
            emit_host_action(json!({"action": "togglePin", "id": id}));
        }
    });
    win.on_detail_delete(|| {
        let res = with_state(|st| {
            let inner = st.list_model.inner.borrow();
            if !inner.selection.selected_ids.is_empty() {
                Some((
                    true,
                    json!({
                        "action": "deleteItems",
                        "ids": inner.selection.selected_ids,
                        "skipPinned": false
                    }),
                ))
            } else {
                inner
                    .items
                    .get(inner.selection.active_index)
                    .map(|i| (false, json!({"action": "deleteItem", "id": i.id})))
            }
        })
        .flatten();
        if let Some((was_batch, p)) = res {
            if was_batch {
                if let Some(w) = clone_window() {
                    clear_multi_selection_state(&w);
                }
            }
            emit_host_action(p);
        }
    });
    win.on_detail_copy_color(|val| {
        let v = val.to_string();
        emit_host_action(json!({"action": "copyRawText", "text": v}));
        if let (Some(msg), Some(w)) = (
            with_state(|st| st.locale.tr_fmt("colorCopied", &[("value", &v)])),
            clone_window(),
        ) {
            show_transient_toast(&w, msg);
        }
    });
    win.on_detail_open_file_folder(|path| {
        let target = if !path.is_empty() {
            path.to_string()
        } else {
            with_state(|st| {
                let inner = st.list_model.inner.borrow();
                let item = inner.items.get(inner.selection.active_index)?;
                let text = st
                    .detail_texts
                    .get(&item.id)
                    .cloned()
                    .or_else(|| item.text.clone())
                    .unwrap_or_else(|| item.preview.clone());
                parse_file_entries(&text, false).into_iter().next().map(|f| f.full_path)
            })
            .flatten()
            .unwrap_or_default()
        };
        if !target.is_empty() {
            emit_host_action(json!({"action": "openFolder", "path": target}));
        }
    });
    win.on_detail_copy_file_paths(|| {
        let text = with_state(|st| {
            let inner = st.list_model.inner.borrow();
            let item = inner.items.get(inner.selection.active_index)?;
            Some(
                st.detail_texts
                    .get(&item.id)
                    .cloned()
                    .or_else(|| item.text.clone())
                    .unwrap_or_else(|| item.preview.clone()),
            )
        })
        .flatten();
        if let Some(t) = text {
            emit_host_action(json!({"action": "copyRawText", "text": t}));
        }
    });

    win.on_detail_edit_note(|| {
        if let Some(idx) = with_state(|st| st.list_model.inner.borrow().selection.active_index) {
            open_note_editor_for_row(idx);
        }
    });
    win.on_submit_item_note(|id_str, note_str| {
        let Some(id) = id_str.as_str().parse::<u64>().ok() else { return };
        let clean = note_str.trim().to_string();
        if let Some(w) = clone_window() {
            w.set_editing_note_item_id(SharedString::default());
            restore_root_focus_if_interactive(&w);
            if let Some(msg) = with_state(|st| st.locale.tr("noteSavedToast")) {
                show_transient_toast(&w, msg);
            }
        }
        emit_host_action(json!({"action": "setItemNote", "id": id, "note": clean}));
    });

    // 8. 键盘命令路由（交互激活态与无焦点导航态统一复用）与回收站回调接线
    win.on_key_command(|key, alt, ctrl, shift| {
        handle_keyboard_command(key.as_str(), alt, ctrl, shift);
    });
    crate::trash_ops::wire_trash_callbacks(win);
    crate::pin_order::wire_pin_order_callbacks(win);
}

fn open_note_editor_for_row(idx: usize) {
    let target = with_state(|st| {
        st.list_model.inner.borrow().items.get(idx).map(|it| (it.id, it.note.clone()))
    }).flatten();
    let (Some((id, note)), Some(w)) = (target, clone_window()) else { return };
    cancel_hover_preview_now();
    if let Some(hwnd) = extract_win32_hwnd(w.window()) {
        activate_window_for_typing(hwnd);
    }
    w.set_window_focused(true);
    w.set_note_editor_draft(SharedString::from(note));
    w.set_editing_note_item_id(SharedString::from(id.to_string()));
}

fn handle_keyboard_command(key: &str, alt: bool, ctrl: bool, shift: bool) {
    let Some(win) = clone_window() else { return };
    if crate::trash_ops::intercept_keyboard_command(&win, key, alt, ctrl, shift) { return; }
    if crate::pin_order::handle_pin_move_shortcut(&win, key) { return; }

    if key == "Escape" {
        win32_host::mark_escape_handled_by_slint();
        let ime_composing = extract_win32_hwnd(win.window())
            .map(win32_host::reconcile_ime_composing_state)
            .unwrap_or_else(is_ime_composing);
        if ime_composing {
            return;
        }
        if win.get_ctx_menu_open() {
            win.set_ctx_menu_open(false);
            sync_detail_pane_to_window(&win);
            restore_root_focus_if_interactive(&win);
            return;
        }
        if win.get_group_picker_mode() != 0 {
            win.set_group_picker_mode(0);
            sync_detail_pane_to_window(&win);
            restore_root_focus_if_interactive(&win);
            return;
        }
        if win.get_clear_history_confirm() {
            win.set_clear_history_confirm(false);
            with_state(|st| {
                st.clear_confirm_timer = None;
            });
            restore_root_focus_if_interactive(&win);
            return;
        }
        if win.get_detail_is_editing() {
            win.set_detail_is_editing(false);
            sync_detail_pane_to_window(&win);
            restore_root_focus_if_interactive(&win);
            return;
        }
        if win.get_creating_group() {
            win.set_creating_group(false);
            win.set_new_group_draft(SharedString::default());
            sync_detail_pane_to_window(&win);
            restore_root_focus_if_interactive(&win);
            return;
        }
        if !win.get_editing_note_item_id().is_empty() {
            win.set_editing_note_item_id(SharedString::default());
            sync_detail_pane_to_window(&win);
            restore_root_focus_if_interactive(&win);
            return;
        }
        if !win.get_renaming_group_id().is_empty() {
            win.set_renaming_group_id(SharedString::default());
            sync_detail_pane_to_window(&win);
            restore_root_focus_if_interactive(&win);
            return;
        }
        let had_multi = with_state(|st| {
            !st.list_model.inner.borrow().selection.selected_ids.is_empty() || st.multi_select_mode
        })
        .unwrap_or(false);
        if had_multi {
            clear_multi_selection_state(&win);
            restore_root_focus_if_interactive(&win);
            return;
        }
        perform_local_hide(&win, true);
        return;
    }

    if key == "FocusSearch" {
        if let Some(hwnd) = extract_win32_hwnd(win.window()) {
            activate_window_for_typing(hwnd);
        }
        win.invoke_focus_search();
        return;
    }

    if let Some(digit_str) = key.strip_prefix("AltDigit:") {
        if let Ok(d) = digit_str.parse::<usize>() {
            if (1..=9).contains(&d) {
                // auto_paste_override 传 None，严格遵循用户设置中的 autoPaste（支持“仅复制不自动粘贴”）
                activate_item_index(d - 1, if shift { Some(true) } else { None }, None);
            }
        }
        return;
    }

    if let Some(digit_str) = key.strip_prefix("Digit:") {
        if let Ok(d) = digit_str.parse::<usize>() {
            if (1..=9).contains(&d) {
                move_active_row_to(&win, d - 1);
            }
        }
        return;
    }

    match key {
        "ArrowUp" | "ArrowDown" => {
            let delta = if key == "ArrowUp" { -1 } else { 1 };
            if shift {
                let res = with_state(|st| {
                    let (target, cnt) = {
                        let mut inner = st.list_model.inner.borrow_mut();
                        let ordered: Vec<u64> = inner.items.iter().map(|i| i.id).collect();
                        inner.selection = apply_range_extend_by_keyboard(
                            &inner.selection,
                            &ordered,
                            delta,
                            st.multi_select_mode,
                        );
                        (inner.selection.active_index, inner.selection.selected_ids.len())
                    };
                    st.list_model.notify_all_rows_changed();
                    (target, cnt, st.locale.clone())
                });
                if let Some((target, cnt, locale)) = res {
                    win.invoke_scroll_list_to_row(target as i32);
                    sync_selection_bar_to_window(&win, &locale, cnt);
                    sync_detail_pane_to_window(&win);
                }
            } else {
                let next = with_state(|st| {
                    let inner = st.list_model.inner.borrow();
                    let len = inner.items.len();
                    if len == 0 {
                        return None;
                    }
                    let cur = inner.selection.active_index.min(len - 1);
                    let nxt = if delta < 0 {
                        if cur == 0 { len - 1 } else { cur - 1 }
                    } else {
                        (cur + 1) % len
                    };
                    Some(nxt)
                })
                .flatten();
                if let Some(n) = next {
                    move_active_row_to(&win, n);
                }
            }
        }
        "PageUp" | "PageDown" => {
            let next = with_state(|st| {
                let effective_density = resolve_effective_list_density(&st.settings, &st.filter_kind);
                let step = page_step_for_density(effective_density);
                let delta = if key == "PageUp" { -step } else { step };
                let inner = st.list_model.inner.borrow();
                let len = inner.items.len();
                if len == 0 {
                    return None;
                }
                let cur = inner.selection.active_index.min(len - 1) as i32;
                Some((cur + delta).clamp(0, (len - 1) as i32) as usize)
            })
            .flatten();
            if let Some(n) = next {
                move_active_row_to(&win, n);
            }
        }
        "Home" => {
            move_active_row_to(&win, 0);
        }
        "End" => {
            let last = with_state(|st| st.list_model.inner.borrow().items.len().checked_sub(1))
                .flatten();
            if let Some(idx) = last {
                move_active_row_to(&win, idx);
            }
        }
        "Enter" => {
            win32_host::mark_enter_handled_by_slint();
            let ime_composing = extract_win32_hwnd(win.window())
                .map(win32_host::reconcile_ime_composing_state)
                .unwrap_or_else(is_ime_composing);
            if ime_composing
                || win.get_detail_is_editing()
                || win.get_creating_group()
                || !win.get_renaming_group_id().is_empty()
                || !win.get_editing_note_item_id().is_empty()
                || win.get_group_picker_mode() != 0
                || win.get_ctx_menu_open()
            {
                return;
            }
            let effective_shift = shift || is_shift_pressed();
            activate_selected_or_batch(if effective_shift { Some(true) } else { None });
        }
        "SelectAll" => {
            win.invoke_batch_select_all();
        }
        "Space" => {
            let open_img_id = with_state(|st| {
                let inner = st.list_model.inner.borrow();
                if !st.multi_select_mode && inner.selection.selected_ids.is_empty() {
                    inner.items.get(inner.selection.active_index)
                        .filter(|it| it.kind == "image")
                        .map(|it| it.id)
                } else {
                    None
                }
            }).flatten();
            if let Some(img_id) = open_img_id {
                emit_host_action(json!({"action": "openImageViewer", "id": img_id}));
                return;
            }
            let res = with_state(|st| {
                let cnt = {
                    let mut inner = st.list_model.inner.borrow_mut();
                    let ordered: Vec<u64> = inner.items.iter().map(|i| i.id).collect();
                    inner.selection = apply_toggle_active_selection(&inner.selection, &ordered);
                    inner.selection.selected_ids.len()
                };
                st.list_model.notify_all_rows_changed();
                (cnt, st.locale.clone())
            });
            if let Some((cnt, locale)) = res {
                sync_selection_bar_to_window(&win, &locale, cnt);
            }
        }
        "EditNote" => {
            // 若当前已在编辑正文/建组/改组名/编辑备注，避免误覆盖正在敲的草稿
            if win.get_detail_is_editing()
                || win.get_creating_group()
                || !win.get_renaming_group_id().is_empty()
                || !win.get_editing_note_item_id().is_empty()
            {
                return;
            }
            if let Some(idx) = with_state(|st| st.list_model.inner.borrow().selection.active_index) {
                open_note_editor_for_row(idx);
            }
        }
        "TogglePin" => {
            win.invoke_detail_toggle_pin();
        }
        "QueueSelected" => {
            win.invoke_batch_enqueue_queue();
        }
        "Delete" => {
            win.invoke_detail_delete();
        }
        "GroupPrev" | "GroupNext" => {
            win32_host::mark_group_nav_handled_by_slint();
            let is_typing = win.get_detail_is_editing()
                || win.get_creating_group()
                || !win.get_renaming_group_id().is_empty();
            let modal_open = win.get_group_picker_mode() != 0;
            if !is_typing && !modal_open {
                cycle_group(if key == "GroupPrev" { -1 } else { 1 });
            }
        }
        "ArrowLeft" | "ArrowRight" => {
            let is_typing = win.get_detail_is_editing()
                || win.get_creating_group()
                || !win.get_renaming_group_id().is_empty();
            let modal_open = win.get_group_picker_mode() != 0;
            let search_focused = win.get_search_input_focused();
            let search_empty = win.get_search_query().is_empty();
            let has_groups = with_state(|st| !st.groups.is_empty()).unwrap_or(false);
            if !modal_open
                && should_trigger_group_switch_key(
                    is_typing,
                    has_groups,
                    search_focused,
                    search_empty,
                    alt || ctrl,
                )
            {
                win32_host::mark_group_nav_handled_by_slint();
                cycle_group(if key == "ArrowLeft" { -1 } else { 1 });
            }
        }
        _ => {}
    }
}

fn move_active_row_to(win: &ClipboardPopupWindow, target: usize) {
    let changed = with_state(|st| {
        let mut inner = st.list_model.inner.borrow_mut();
        if target >= inner.items.len() {
            return None;
        }
        let prev = inner.selection.active_index;
        inner.selection.active_index = target;
        inner.selection.anchor_id = Some(inner.items[target].id);
        Some(vec![prev, target])
    })
    .flatten();
    if let Some(rows) = changed {
        with_state(|st| st.list_model.notify_rows_changed(&rows));
        win.invoke_scroll_list_to_row(target as i32);
        sync_detail_pane_to_window(win);
    }
}

fn initial_rect_from_payload(rect: &RectSpec, maximized: bool) -> Option<(i32, i32, u32, u32)> {
    if maximized {
        return None;
    }
    let w = rect.width();
    let h = rect.height();
    if w >= 300 && h >= 240 {
        Some((rect.left, rect.top, w as u32, h as u32))
    } else {
        None
    }
}

fn ensure_window_created_and_styled(
    no_activate: bool,
    initial_rect: Option<(i32, i32, u32, u32)>,
) -> Option<ClipboardPopupWindow> {
    if let Some(existing) = clone_window() {
        return Some(existing);
    }
    // 锁 2：冷启首次建窗前有界收敛思源黑体（SSD 10~25ms 100% 首帧直达零热切，慢速 HDD 超过 120ms 零阻塞放行）
    let _ = try_register_prefetched_noto_sc(Duration::from_millis(COLD_FONT_FIRST_FRAME_WAIT_MS));
    let _guard = WindowCreateHintsGuard::enter(no_activate, initial_rect);
    let win = ClipboardPopupWindow::new().ok()?;
    // 关键修复：建窗后立刻显式写入 PhysicalSize，令 i-slint-backend-winit 置 has_explicit_size=true，
    // 彻底封死 ShownFirstTime 时 winit 调用 resize_window(preferred_size) 把固定尺寸覆盖回 760x560 的暗坑！
    if let Some((_, _, w, h)) = initial_rect {
        win.window().set_size(slint::PhysicalSize::new(w, h));
    }
    wire_window_callbacks(&win);

    // 拦截 OS 级关闭请求：常规热窗执行 0ms 本地隐藏，系统关机态直接放行并退出事件循环绝不拦死
    let win_weak_close = win.as_weak();
    win.window().on_close_requested(move || {
        if win32_host::is_os_shutdown_in_progress()
            || RUNTIME_SHUTTING_DOWN.load(Ordering::Acquire)
        {
            let _ = slint::quit_event_loop();
            return CloseRequestResponse::HideWindow;
        }
        if let Some(w) = win_weak_close.upgrade() {
            perform_local_hide(&w, true);
        }
        CloseRequestResponse::KeepWindowShown
    });

    // 关键修复：winit 0.30 在首次 show() 期间于事件循环 Resized/RedrawRequested 时才物化 Win32 HWND；
    // 挂接 on_winit_window_event 在首帧前瞬间完成 HWND 捕获、圆角/置顶/坐标设置与 windowReady 上报！
    let win_weak_ev = win.as_weak();
    win.window().on_winit_window_event(move |_winit_win, ev| {
        use slint::winit_030::winit::event::WindowEvent;
        match ev {
            WindowEvent::Resized(_)
            | WindowEvent::Moved(_)
            | WindowEvent::Focused(_)
            | WindowEvent::RedrawRequested => {
                if let Some(w) = win_weak_ev.upgrade() {
                    finalize_hwnd_setup(&w);
                }
            }
            _ => {}
        }
        slint::winit_030::EventResult::Propagate
    });

    with_state(|st| {
        st.window = Some(win.clone_strong());
    });
    sync_all_state_to_window(&win);
    Some(win)
}

fn finalize_hwnd_setup(win: &ClipboardPopupWindow) {
    let Some(hwnd) = extract_win32_hwnd(win.window()) else {
        return;
    };
    set_active_hwnd(hwnd.0 as isize);
    ensure_window_subclass(hwnd);
    win32_host::sanitize_frameless_window_styles(hwnd);

    let pending = with_state(|st| {
        if !st.pending_init.needs_init {
            return None;
        }
        st.pending_init.needs_init = false;
        Some((
            st.pending_init.rect.clone(),
            st.pending_init.dark,
            st.pending_init.no_activate,
            st.pending_init.pinned,
            st.pending_init.maximized,
            st.pending_init.show_start.take(),
        ))
    })
    .flatten();

    if let Some((rect, dark, no_activate, pinned, maximized, show_start)) = pending {
        let _ = win32_host::unregister_winit_raw_input_devices();
        win.window().with_winit_window(|ww| {
            ww.set_min_inner_size(Some(LogicalSize::new(380.0_f64, 360.0_f64)));
        });
        set_no_activate_mode(hwnd, no_activate);
        set_window_topmost(hwnd, true);
        if maximized {
            set_window_maximized(hwnd, true);
        } else {
            if is_window_maximized(hwnd) {
                set_window_maximized(hwnd, false);
            }
            if rect.width() >= 300 && rect.height() >= 240 {
                apply_window_rect_two_stage(hwnd, rect.left, rect.top, rect.right, rect.bottom, true);
            }
        }
        apply_popup_chrome(hwnd, dark, 12, maximized);
        let dpi_scale = win.window().scale_factor().max(1.0);
        with_state(|st| {
            st.list_model.inner.borrow_mut().dpi_scale = dpi_scale;
        });
        if let Some(start) = show_start {
            LAST_SHOW_US.store(start.elapsed().as_micros() as u64, Ordering::Release);
        }
        emit_host_action(json!({
            "action": "windowReady",
            "hwnd": hwnd.0 as isize,
            "pinned": pinned,
            "maximized": maximized
        }));
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 公开生命周期入口（由 ffi.rs 调用，全量异步零阻塞推送到 Slint 事件循环）
// ─────────────────────────────────────────────────────────────────────────────

pub(crate) fn try_reset_shutdown_flag_when_stopped() -> bool {
    if !RUNTIME_SHUTTING_DOWN.load(Ordering::Acquire) {
        return true;
    }
    if let Ok(guard) = runtime_thread().lock() {
        if !RUNTIME_STARTED.load(Ordering::Acquire) && guard.is_none() {
            // 允许从已完成的 shutdown 状态干净重置，防止 Win10 COM 引用导致
            // FreeLibrary 未将 DLL 卸出内存后重开剪贴板永久初始化失败。
            RUNTIME_SHUTTING_DOWN.store(false, Ordering::Release);
            return true;
        }
    }
    false
}

pub fn init_runtime(
    app_dir: PathBuf,
    blobs_dir: PathBuf,
    cb: ActionCallbackFn,
    user_data: usize,
) -> bool {
    if !try_reset_shutdown_flag_when_stopped() {
        return false;
    }
    if let Ok(mut g) = global_app_dir().lock() {
        *g = app_dir.clone();
    }
    if let Ok(mut g) = global_blobs_dir().lock() {
        *g = blobs_dir.clone();
    }
    if let Ok(mut g) = global_callback().lock() {
        *g = Some(CallbackHolder { func: cb, user_data });
    }
    ensure_slint_thread()
}

fn ensure_slint_thread() -> bool {
    if RUNTIME_SHUTTING_DOWN.load(Ordering::Acquire) {
        return false;
    }
    if RUNTIME_STARTED.load(Ordering::Acquire) {
        return true;
    }

    let mut guard = match runtime_thread().lock() {
        Ok(g) => g,
        Err(_) => return false,
    };
    if RUNTIME_STARTED.load(Ordering::Acquire) {
        return true;
    }

    let cold_start = Instant::now();
    let app_dir = global_app_dir().lock().map(|g| g.clone()).unwrap_or_default();
    let blobs_dir = global_blobs_dir().lock().map(|g| g.clone()).unwrap_or_default();

    let (tx, rx) = mpsc::sync_channel::<bool>(1);
    let handle = match thread::Builder::new()
        .name("Tools3000-ClipSlint".to_string())
        .spawn(move || {
            use slint::winit_030::winit::platform::windows::{
                EventLoopBuilderExtWindows, WindowAttributesExtWindows,
            };

            let mut el_builder =
                slint::winit_030::winit::event_loop::EventLoop::<slint::winit_030::SlintEvent>::with_user_event();
            el_builder.with_any_thread(true);
            let selector = slint::BackendSelector::new()
                .backend_name("winit".to_string())
                .renderer_name("software".to_string())
                .with_winit_event_loop_builder(el_builder)
                .with_winit_window_attributes_hook(|mut attrs| {
                    // 锁 1：剪贴板面板是 100% 不透明窗口（圆角由 Win11 DWM 硬件圆角 / Win10 RGN 接管），
                    // 必须显式禁用 i-slint-backend-winit 默认的 with_transparent(true)，
                    // 彻底根治 DwmEnableBlurBehindWindow 与 GDI WM_ERASEBKGND Alpha=0 冲突引发的冷启穿洞、缺字与乱线！
                    attrs = attrs.with_transparent(false);
                    // 锁 1B：非 Win11 系统（Win10 / Server 2019 / Server 2022 / RDP）关闭 undecorated_shadow，
                    // 杜绝 winit WM_NCCALCSIZE 首帧 top+=1 在无边框剪贴板顶部刷出 1px 蓝色标题栏条
                    attrs = attrs.with_undecorated_shadow(win32_host::should_use_win11_hardware_corners());
                    if let Some(hints) = current_create_hints() {
                        attrs = attrs
                            .with_active(hints.active)
                            .with_skip_taskbar(hints.skip_taskbar);
                        if let Some((x, y, w, h)) = hints.initial_rect {
                            attrs = attrs
                                .with_position(slint::winit_030::winit::dpi::PhysicalPosition::new(x, y))
                                .with_inner_size(slint::winit_030::winit::dpi::PhysicalSize::new(w, h));
                        }
                    }
                    attrs
                });

            if selector.select().is_err() {
                let _ = tx.send(false);
                return;
            }
            // 立即注销 winit 0.30 在 EventLoop::new 时注册的鼠标/键盘 Raw Input 监听，
            // 杜绝同进程 Raw Input 污染宿主 Tools3000.exe 的全局 WH_KEYBOARD_LL 钩子。
            let _ = win32_host::unregister_winit_raw_input_devices();

            // 方案 2B 异步预解码 + 首次冷建窗有界收敛：不阻塞 Slint 线程就绪屏障，
            // SSD 上 ~10~25ms 解码完成即通过 Condvar 被首次建窗直接消费（首帧即思源黑体、零展示中热切）；
            // 极端慢速机械盘若超过 120ms 预算放行，解码完毕后自动异步注册并触发整窗完整重绘。
            if font_loader::cached_noto_sc_family().is_some() {
                NOTO_SC_LOADED.store(true, Ordering::Release);
            } else {
                let app_dir_bg = app_dir.clone();
                if let Ok(mut g) = font_prefetch_gate().0.lock() {
                    g.done = false;
                    g.consumed = false;
                    g.sfnt = None;
                    g.decode_us = 0;
                }
                let _ = thread::Builder::new()
                    .name("T3k-ClipFont".to_string())
                    .spawn(move || {
                        let font_t0 = Instant::now();
                        let sfnt = font_loader::load_and_decode_noto_sc_sfnt_from_disk(&app_dir_bg);
                        let decode_us = font_t0.elapsed().as_micros() as u64;
                        let (lock, cv) = font_prefetch_gate();
                        if let Ok(mut g) = lock.lock() {
                            g.sfnt = sfnt;
                            g.decode_us = decode_us;
                            g.done = true;
                            cv.notify_all();
                        }
                        if RUNTIME_SHUTTING_DOWN.load(Ordering::Acquire) {
                            return;
                        }
                        let _ = slint::invoke_from_event_loop(move || {
                            if try_register_prefetched_noto_sc(Duration::ZERO) {
                                if let Some(w) = clone_window() {
                                    apply_i18n_and_theme_to_window(&w);
                                    // 锁 3：极端慢盘异步迟到热切字体后强制整窗重绘，杜绝 partial 脏区缺字/叠线
                                    request_full_window_redraw(&w);
                                }
                            }
                        });
                    });
            }

            let media_cache: SharedMediaCache = Arc::new(Mutex::new(MediaCache::new(
                blobs_dir,
                Arc::new(|decoded| {
                    let _ = slint::invoke_from_event_loop(move || {
                        handle_media_decoded(decoded);
                    });
                }),
            )));
            if let Ok(mut g) = global_media_cache().lock() {
                *g = Some(media_cache.clone());
            }

            UI_STATE.with(|cell| {
                *cell.borrow_mut() = Some(UiControllerState::new(Some(media_cache)));
            });
            win32_host::set_host_event_sink(Some(Rc::new(|json_str| {
                emit_host_action_raw(json_str);
            })));
            win32_host::set_close_request_sink(Some(Rc::new(|| {
                if let Some(w) = clone_window() {
                    perform_local_hide(&w, true);
                } else {
                    let epoch = CURRENT_SHOW_EPOCH.load(Ordering::Acquire);
                    emit_host_action(json!({"action": "hideWindow", "showEpoch": epoch}));
                }
            })));
            win32_host::set_end_session_sink(Some(Rc::new(|ending| {
                if ending {
                    RUNTIME_SHUTTING_DOWN.store(true, Ordering::Release);
                    RUNTIME_VISIBLE.store(false, Ordering::Release);
                    emit_host_action(json!({"action": "osEndSession", "ending": true}));
                    if let Some(w) = clone_window() {
                        let _ = w.hide();
                    }
                    UI_STATE.with(|c| {
                        if let Ok(mut b) = c.try_borrow_mut() {
                            *b = None;
                        }
                    });
                    let _ = slint::quit_event_loop();
                }
            })));
            win32_host::set_escape_fallback_sink(Some(Rc::new(|| {
                handle_keyboard_command("Escape", false, false, false);
            })));
            win32_host::set_local_state_sink(Some(Rc::new(|ev| {
                match ev {
                    LocalWin32Event::FocusChanged(focused) => {
                        if let Some(w) = clone_window() {
                            w.set_window_focused(focused);
                            if focused && !w.get_search_input_focused() {
                                restore_root_focus_if_interactive(&w);
                            }
                        }
                    }
                    LocalWin32Event::ImeChanged(composing) => {
                        if let Some(w) = clone_window() {
                            w.set_ime_composing(composing);
                        }
                    }
                    LocalWin32Event::MaximizedChanged(maxd) => {
                        with_state(|st| {
                            st.window_state.maximized = maxd;
                        });
                        if let Some(w) = clone_window() {
                            w.set_is_maximized(maxd);
                        }
                    }
                    LocalWin32Event::DpiChanged(dpi) => {
                        let scale = (dpi as f32 / 96.0).max(1.0);
                        with_state(|st| {
                            st.list_model.inner.borrow_mut().dpi_scale = scale;
                        });
                    }
                    LocalWin32Event::PointerGrabCancel => {
                        if let Some(w) = clone_window() {
                            w.set_tooltip_text(SharedString::default());
                            w.window()
                                .dispatch_event(slint::platform::WindowEvent::PointerExited);
                        }
                    }
                    LocalWin32Event::KeyCommand {
                        key,
                        digit,
                        alt,
                        ctrl,
                        shift,
                    } => {
                        if key == "TogglePin" {
                            if let Some(w) = clone_window() {
                                if w.get_detail_is_editing()
                                    || w.get_creating_group()
                                    || !w.get_renaming_group_id().is_empty()
                                {
                                    return;
                                }
                            }
                        }
                        if key == "AltDigit" && (1..=9).contains(&digit) {
                            let cmd = format!("AltDigit:{digit}");
                            handle_keyboard_command(&cmd, alt, ctrl, shift);
                        } else {
                            handle_keyboard_command(key, alt, ctrl, shift);
                        }
                    }
                    LocalWin32Event::GroupNavFallback {
                        step,
                        is_bare_arrow,
                    } => {
                        let Some(w) = clone_window() else { return };
                        let is_typing = w.get_detail_is_editing()
                            || w.get_creating_group()
                            || !w.get_renaming_group_id().is_empty();
                        let modal_open = w.get_group_picker_mode() != 0;
                        let search_focused = w.get_search_input_focused();
                        let search_empty = w.get_search_query().is_empty();
                        let has_groups = with_state(|st| !st.groups.is_empty()).unwrap_or(false);
                        if !modal_open
                            && should_trigger_group_switch_key(
                                is_typing,
                                has_groups,
                                search_focused,
                                search_empty,
                                !is_bare_arrow,
                            )
                        {
                            cycle_group(step);
                        }
                    }
                    LocalWin32Event::EnterFallback { shift } => {
                        let Some(w) = clone_window() else { return };
                        let ime_composing = extract_win32_hwnd(w.window())
                            .map(win32_host::reconcile_ime_composing_state)
                            .unwrap_or_else(is_ime_composing);
                        if win32_host::should_dispatch_enter_fallback(
                            RUNTIME_VISIBLE.load(Ordering::Acquire),
                            ime_composing,
                            false,
                            w.get_detail_is_editing(),
                            w.get_creating_group(),
                            !w.get_renaming_group_id().is_empty(),
                            w.get_group_picker_mode() != 0,
                            w.get_ctx_menu_open(),
                        ) {
                            handle_keyboard_command("Enter", false, false, shift);
                        }
                    }
                    LocalWin32Event::SystemCapabilitiesChanged => {
                        if let Some(w) = clone_window() {
                            apply_i18n_and_theme_to_window(&w);
                            with_state(|st| {
                                st.list_model.notify_all_rows_changed();
                            });
                            sync_detail_pane_to_window(&w);
                            if RUNTIME_VISIBLE.load(Ordering::Acquire) {
                                request_full_window_redraw(&w);
                            }
                        }
                    }
                }
            })));
            win32_host::set_native_drag_trigger_sink(Some(Rc::new(|hwnd, item_id, lbutton_down| {
                NATIVE_DRAG_TRIGGERS.fetch_add(1, Ordering::AcqRel);
                if !lbutton_down {
                    finish_drag_ui_state();
                    return;
                }
                let handler = global_native_drag_handler().lock().ok().and_then(|g| *g);
                if let Some(h) = handler {
                    // 核心架构保障：在 Tools3000-ClipSlint 同线程同步跑完 DoDragDrop，0ms 阻塞 C++ 主线程！
                    let _ = h.exec(item_id, hwnd.0 as isize);
                    finish_drag_ui_state();
                } else {
                    emit_host_action(json!({"action": "startNativeDrag", "id": item_id}));
                }
            })));

            let tx_ready = tx.clone();
            let _ = slint::invoke_from_event_loop(move || {
                // 事件循环真正进入主循环后再幂等移除一次 winit Raw Input 注册（兼容延迟建 EventLoop）
                let _ = win32_host::unregister_winit_raw_input_devices();
                let _ = tx_ready.send(true);
            });

            // 线程退出清理哨兵：即使事件循环万一因极端异常 unwind，也确保确定性清理状态并通知宿主自愈重启
            struct RuntimeThreadExitGuard;
            impl Drop for RuntimeThreadExitGuard {
                fn drop(&mut self) {
                    let unexpected = !RUNTIME_SHUTTING_DOWN.load(Ordering::Acquire);
                    RUNTIME_VISIBLE.store(false, Ordering::Release);
                    RUNTIME_STARTED.store(false, Ordering::Release);
                    UI_STATE.with(|cell| {
                        if let Ok(mut b) = cell.try_borrow_mut() {
                            *b = None;
                        }
                    });
                    if let Ok(mut g) = global_media_cache().lock() {
                        *g = None;
                    }
                    set_active_hwnd(0);
                    cleanup_thread_local_resources();
                    if unexpected {
                        emit_host_action(json!({"action": "runtimeExited"}));
                    }
                }
            }
            let _exit_guard = RuntimeThreadExitGuard;

            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _ = slint::run_event_loop_until_quit();
            }));
        }) {
        Ok(h) => h,
        Err(_) => return false,
    };

    match rx.recv_timeout(Duration::from_secs(15)) {
        Ok(true) => {
            *guard = Some(handle);
            RUNTIME_STARTED.store(true, Ordering::Release);
            COLD_INIT_US.store(cold_start.elapsed().as_micros() as u64, Ordering::Release);
            true
        }
        _ => {
            let _ = handle.join();
            false
        }
    }
}

fn handle_media_decoded(decoded: DecodedMediaResult) {
    let media = global_media_cache().lock().ok().and_then(|g| g.clone());
    if let Some(mc) = media {
        if let Ok(mut guard) = mc.lock() {
            guard.insert_decoded(decoded.clone());
        }
    }
    let Some(win) = clone_window() else { return };
    match decoded {
        DecodedMediaResult::Thumb { key, .. } => {
            let rows: Vec<usize> = with_state(|st| {
                st.list_model
                    .inner
                    .borrow()
                    .items
                    .iter()
                    .enumerate()
                    .filter(|(_, it)| it.image_file == key.file_name)
                    .map(|(i, _)| i)
                    .collect()
            })
            .unwrap_or_default();
            if !rows.is_empty() {
                with_state(|st| st.list_model.notify_rows_changed(&rows));
            }
        }
        DecodedMediaResult::Preview { item_id, bitmap, .. } => {
            let is_current = with_state(|st| {
                let inner = st.list_model.inner.borrow();
                inner
                    .items
                    .get(inner.selection.active_index)
                    .map(|i| i.id == item_id)
                    .unwrap_or(false)
            })
            .unwrap_or(false);
            if is_current {
                win.set_detail_preview_image(rgba_to_slint_image(&bitmap));
                win.set_detail_has_preview_image(true);
            }
        }
        DecodedMediaResult::AppIcon { app_key, .. } => {
            let rows: Vec<usize> = with_state(|st| {
                st.list_model
                    .inner
                    .borrow()
                    .items
                    .iter()
                    .enumerate()
                    .filter(|(_, it)| it.source_app.trim().to_ascii_lowercase() == app_key)
                    .map(|(i, _)| i)
                    .collect()
            })
            .unwrap_or_default();
            if !rows.is_empty() {
                with_state(|st| st.list_model.notify_rows_changed(&rows));
                sync_detail_pane_to_window(&win);
            }
        }
        DecodedMediaResult::FileEntries {
            item_id,
            gen,
            entries,
        } => {
            let gen_fresh = global_media_cache()
                .lock()
                .ok()
                .and_then(|g| g.as_ref().and_then(|mc| mc.lock().ok().map(|c| c.current_file_probe_gen() == gen)))
                .unwrap_or(false);
            if !gen_fresh {
                return;
            }
            let current_locale = with_state(|st| {
                let inner = st.list_model.inner.borrow();
                let matches = inner
                    .items
                    .get(inner.selection.active_index)
                    .map(|i| i.id == item_id && i.kind == "files")
                    .unwrap_or(false);
                if matches {
                    Some(st.locale.clone())
                } else {
                    None
                }
            })
            .flatten();
            if let Some(locale) = current_locale {
                let count_str = entries.len().to_string();
                win.set_detail_files_count_label(SharedString::from(
                    locale.tr_fmt("filesCountBadge", &[("count", &count_str)]),
                ));
                let views: Vec<DetailFileItemView> = entries
                    .into_iter()
                    .map(|f| DetailFileItemView {
                        full_path: SharedString::from(f.full_path),
                        file_name: SharedString::from(f.file_name),
                        parent_dir: SharedString::from(f.parent_dir),
                        exists: f.exists,
                        is_dir: f.is_dir,
                    })
                    .collect();
                win.set_detail_file_items(ModelRc::new(VecModel::from(views)));
            }
        }
    }
}

pub fn shutdown_runtime() {
    RUNTIME_SHUTTING_DOWN.store(true, Ordering::Release);
    RUNTIME_VISIBLE.store(false, Ordering::Release);
    set_native_drag_handler(None, 0);
    if RUNTIME_STARTED.load(Ordering::Acquire) {
        let _ = slint::invoke_from_event_loop(|| {
            if let Some(w) = clone_window() {
                let _ = w.hide();
            }
            UI_STATE.with(|c| {
                if let Ok(mut b) = c.try_borrow_mut() {
                    *b = None;
                }
            });
            let _ = slint::quit_event_loop();
        });
    }
    // 无论事件循环是否已提前退出，必须始终 join UI 线程句柄，杜绝 FreeLibrary 竞态
    if let Ok(mut g) = runtime_thread().lock() {
        if let Some(h) = g.take() {
            let _ = h.join();
        }
    }
    RUNTIME_STARTED.store(false, Ordering::Release);
    set_active_hwnd(0);
}

pub fn show_window(payload: ShowPayload) -> bool {
    if !ensure_slint_thread() {
        return false;
    }
    let show_start = Instant::now();
    if payload.show_epoch > 0 {
        CURRENT_SHOW_EPOCH.store(payload.show_epoch, Ordering::Release);
        win32_host::set_show_epoch(payload.show_epoch);
    }
    RUNTIME_VISIBLE.store(true, Ordering::Release);
    let posted = slint::invoke_from_event_loop(move || {
        if payload.show_epoch > 0
            && payload.show_epoch < CURRENT_SHOW_EPOCH.load(Ordering::Acquire)
        {
            return;
        }
        let want_auto_focus_search = payload.auto_focus_search || !payload.preserve_focus;
        let effective_preserve_focus = !want_auto_focus_search;
        let was_cold_create = clone_window().is_none();
        let initial_rect = initial_rect_from_payload(&payload.rect, payload.maximized);
        let caps = tools3000_win32_shell::refresh_runtime_capabilities();
        let Some(win) = ensure_window_created_and_styled(effective_preserve_focus, initial_rect) else {
            return;
        };
        with_state(|st| {
            if let Some(scale) = payload.ui_scale {
                st.ui_scale = clamp_ui_scale(scale);
            }
            let effective_scale =
                resolve_clipboard_effective_ui_scale(st.ui_scale, caps.text_scale_factor);
            st.list_model.inner.borrow_mut().ui_scale = effective_scale;
            st.window_state = WindowStatePayload {
                pinned: payload.pinned,
                maximized: payload.maximized,
                position_mode: payload.position_mode.clone(),
                fixed_locked: payload.fixed_locked,
                lock_bounds: payload.lock_bounds,
                size_locked: payload.size_locked,
            };
            // 每次呼出重置瞬态多选、首行激活与拖拽标记，确保回到干净首行体验
            st.multi_select_mode = false;
            st.ctx_menu_row = -1;
            st.suppress_next_click_item_id = 0;
            st.group_wheel_acc.reset();
            {
                let mut inner = st.list_model.inner.borrow_mut();
                inner.dragging_item_id = 0;
                inner.selection.selected_ids.clear();
                inner.selection.shift_base_ids = None;
                inner.selection.active_index = 0;
                inner.selection.anchor_id = inner.items.first().map(|i| i.id);
            }
            st.list_model.notify_all_rows_changed();
            st.pending_init = PendingHwndInit {
                needs_init: true,
                rect: payload.rect.clone(),
                dark: st.dark,
                no_activate: effective_preserve_focus,
                pinned: payload.pinned,
                maximized: payload.maximized,
                show_start: Some(show_start),
            };
        });

        win.set_ctx_menu_open(false);
        win.set_group_picker_mode(0);
        win.set_clear_history_confirm(false);
        crate::trash_ops::reset_on_hide(&win);
        win.set_detail_is_editing(false);
        with_state(|st| {
            st.clear_confirm_timer = None;
        });
        win.set_creating_group(false);
        win.set_renaming_group_id(SharedString::default());
        win.set_editing_note_item_id(SharedString::default());
        win.set_list_is_scrolling(false);
        win32_host::reset_wheel_cursor_throttle();
        win.set_dragging_card(false);
        win.set_tooltip_text(SharedString::default());
        win.set_window_focused(want_auto_focus_search);
        win.set_ime_composing(false);
        if payload.split_ratio >= 0.34 && payload.split_ratio <= 0.72 {
            win.set_split_ratio(payload.split_ratio);
        }
        sync_all_state_to_window(&win);
        if want_auto_focus_search {
            win.invoke_focus_search();
        } else {
            win.invoke_reset_focus_to_root();
        }
        win.invoke_scroll_list_to_row(0);

        // 关键防并发：冷建窗尚未物化 HWND 时先同步原子标志，防止 win.show() 期间瞬态 WM_ACTIVATE 误发 windowActivated (#117)
        set_no_activate_flag(effective_preserve_focus);
        // 若 HWND 已存在，先同步无抢焦属性、异步排队复位残留指针捕获并预落位再显示，避免旧位置闪跳 1 帧或旧光标残留
        if let Some((_, _, w_px, h_px)) = initial_rect {
            win.window().set_size(slint::PhysicalSize::new(w_px, h_px));
        }
        if let Some(hwnd) = extract_win32_hwnd(win.window()) {
            // 呼出落位后按实时物理光标重悬停（rehover_client = true），彻底消除呼出后未晃动鼠标时
            // cursor_pos 停留在 (-10000, -10000) 导致首格滚轮失效的问题
            schedule_pointer_grab_reset(hwnd, true);
            set_no_activate_mode(hwnd, effective_preserve_focus);
            if !payload.maximized && payload.rect.width() >= 300 && payload.rect.height() >= 240 {
                if is_window_maximized(hwnd) {
                    set_window_maximized(hwnd, false);
                }
                apply_window_rect_two_stage(
                    hwnd,
                    payload.rect.left,
                    payload.rect.top,
                    payload.rect.right,
                    payload.rect.bottom,
                    true,
                );
            }
        }

        let _ = win.show();
        finalize_hwnd_setup(&win);

        // 关键防漂移终极锁：winit 的 WindowFlags::apply_diff 在 win.show() 期间会重写 GWL_EXSTYLE
        // （剥离 WS_EX_NOACTIVATE）并可能因 ShownFirstTime / WM_DPICHANGED 改写窗口几何；
        // 因此无论 on_winit_window_event 是否已提前消耗 needs_init，show() 后均无条件执行终态校准！
        if let Some(hwnd) = extract_win32_hwnd(win.window()) {
            let dark = with_state(|st| st.dark).unwrap_or(false);
            set_no_activate_mode(hwnd, effective_preserve_focus);
            set_window_topmost(hwnd, true);
            if payload.maximized {
                set_window_maximized(hwnd, true);
            } else {
                if is_window_maximized(hwnd) {
                    set_window_maximized(hwnd, false);
                }
                if payload.rect.width() >= 300 && payload.rect.height() >= 240 {
                    apply_window_rect_two_stage(
                        hwnd,
                        payload.rect.left,
                        payload.rect.top,
                        payload.rect.right,
                        payload.rect.bottom,
                        true,
                    );
                }
            }
            apply_popup_chrome(hwnd, dark, 12, payload.maximized);
            if want_auto_focus_search {
                activate_window_for_typing(hwnd);
                win.invoke_focus_search();
            }
            // 锁 3：show() 完成后立即触发全窗重绘，根治 softbuffer 隐藏态预渲染 (age=1) + SWP_FRAMECHANGED 吞帧导致的冷启缺画
            request_full_window_redraw(&win);
        }

        // 冷创建首次 show() 后再排一帧兜底全窗刷新（即使本 tick 中 winit 合并了 RedrawRequested 或延后物化 HWND，也能 100% 完整上屏）
        if was_cold_create || extract_win32_hwnd(win.window()).is_none() || want_auto_focus_search {
            let weak = win.as_weak();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(w) = weak.upgrade() {
                    finalize_hwnd_setup(&w);
                    if RUNTIME_VISIBLE.load(Ordering::Acquire) {
                        if want_auto_focus_search {
                            if let Some(hwnd) = extract_win32_hwnd(w.window()) {
                                activate_window_for_typing(hwnd);
                            }
                            w.invoke_focus_search();
                        }
                        request_full_window_redraw(&w);
                    }
                }
            });
        }
    });
    if posted.is_err() {
        RUNTIME_VISIBLE.store(false, Ordering::Release);
        RUNTIME_STARTED.store(false, Ordering::Release);
        set_active_hwnd(0);
        return false;
    }
    true
}

pub fn hide_window() {
    RUNTIME_VISIBLE.store(false, Ordering::Release);
    if !RUNTIME_STARTED.load(Ordering::Acquire) {
        return;
    }
    let expected_epoch = CURRENT_SHOW_EPOCH.load(Ordering::Acquire);
    let _ = slint::invoke_from_event_loop(move || {
        // 防竞态：若在异步排队期间用户已经重新呼出了剪贴板，严禁旧 hide_window 反手把刚重开的新窗藏掉！
        if RUNTIME_VISIBLE.load(Ordering::Acquire)
            || CURRENT_SHOW_EPOCH.load(Ordering::Acquire) > expected_epoch
        {
            return;
        }
        if let Some(w) = clone_window() {
            perform_local_hide(&w, false);
        } else {
            with_state(|st| {
                st.detail_texts.clear();
                st.last_reported_preview_image_id = 0;
            });
        }
    });
}

pub fn trim_caches() {
    trim_caches_tiered(true, Some(0));
}

pub fn trim_caches_tiered(clear_preview: bool, keep_hot_thumbs: Option<usize>) {
    if !RUNTIME_STARTED.load(Ordering::Acquire) {
        return;
    }
    let _ = slint::invoke_from_event_loop(move || {
        if clear_preview {
            if let Some(w) = clone_window() {
                w.set_detail_has_preview_image(false);
                w.set_detail_preview_image(Image::default());
            }
            with_state(|st| {
                st.detail_texts.clear();
                st.detail_sidecar_ids.clear();
                st.last_reported_preview_image_id = 0;
                st.list_model.image_handles.borrow_mut().clear_thumbs();
            });
        }
        if let Ok(g) = global_media_cache().lock() {
            if let Some(mc) = g.as_ref() {
                if let Ok(mut cache) = mc.lock() {
                    cache.trim_tiered(clear_preview, keep_hot_thumbs);
                }
            }
        }
    });
}

pub fn configure_cache_budget(max_thumbs: usize) {
    if !RUNTIME_STARTED.load(Ordering::Acquire) {
        return;
    }
    if let Ok(g) = global_media_cache().lock() {
        if let Some(mc) = g.as_ref() {
            if let Ok(mut cache) = mc.lock() {
                cache.set_max_thumbs(max_thumbs);
            }
        }
    }
}

pub fn set_loading(loading: bool) {
    if !RUNTIME_STARTED.load(Ordering::Acquire) {
        return;
    }
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(w) = clone_window() {
            w.set_is_loading(loading);
        }
    });
}

pub fn purge_window() {
    RUNTIME_VISIBLE.store(false, Ordering::Release);
    set_active_hwnd(0);
    if !RUNTIME_STARTED.load(Ordering::Acquire) {
        return;
    }
    let _ = slint::invoke_from_event_loop(|| {
        // 防竞态：若在异步排队期间用户重新呼出了弹窗，绝不销毁刚显示的新窗！
        if RUNTIME_VISIBLE.load(Ordering::Acquire) {
            return;
        }
        if let Some(w) = clone_window() {
            let _ = w.hide();
        }
        with_state(|st| {
            st.window = None;
            st.detail_texts.clear();
            st.detail_sidecar_ids.clear();
            st.clear_confirm_timer = None;
            st.last_reported_preview_image_id = 0;
        });
        set_active_hwnd(0);
        if let Ok(g) = global_media_cache().lock() {
            if let Some(mc) = g.as_ref() {
                if let Ok(mut cache) = mc.lock() {
                    cache.trim_heavy_caches();
                }
            }
        }
    });
}

pub fn set_appearance(payload: AppearancePayload) {
    if !RUNTIME_STARTED.load(Ordering::Acquire) {
        return;
    }
    let _ = slint::invoke_from_event_loop(move || {
        let caps = tools3000_win32_shell::refresh_runtime_capabilities();
        with_state(|st| {
            st.dark = payload.dark;
            if !payload.accent_color.is_empty() {
                st.accent_color = payload.accent_color;
            }
            if !payload.font_family.is_empty() {
                st.font_family_pref = payload.font_family;
            }
            if let Some(scale) = payload.ui_scale {
                st.ui_scale = clamp_ui_scale(scale);
            }
            let effective_scale =
                resolve_clipboard_effective_ui_scale(st.ui_scale, caps.text_scale_factor);
            st.list_model.inner.borrow_mut().ui_scale = effective_scale;
            let locale = LocaleBundle::new(
                &payload.language_tag,
                payload.is_rtl,
                payload.custom_overrides,
            );
            st.locale = locale.clone();
            st.list_model.inner.borrow_mut().locale = locale;
            st.list_model.notify_all_rows_changed();
        });
        if let Some(w) = clone_window() {
            apply_i18n_and_theme_to_window(&w);
            sync_detail_pane_to_window(&w);
            if let Some(hwnd) = extract_win32_hwnd(w.window()) {
                let (dark, maxd) = with_state(|st| (st.dark, st.window_state.maximized))
                    .unwrap_or((false, false));
                apply_popup_chrome(hwnd, dark, 12, maxd);
                if RUNTIME_VISIBLE.load(Ordering::Acquire) {
                    request_full_window_redraw(&w);
                }
            }
        }
    });
}

pub fn set_items_snapshot(snapshot: QuerySnapshotDto, request_seq: u64) {
    if !RUNTIME_STARTED.load(Ordering::Acquire) {
        return;
    }
    let _ = slint::invoke_from_event_loop(move || {
        let info = with_state(|st| {
            if request_seq != 0 && request_seq < st.latest_query_seq {
                return None;
            }
            st.total_count = snapshot.total;
            st.pinned_count = snapshot.pinned_count;
            st.trash.trash_count = snapshot.trash_count;
            if st.trash.trash_mode { return None; }
            let ordered: Vec<u64> = snapshot.items.iter().map(|i| i.id).collect();
            let (sel_cnt, update_plan, follow_row) = {
                enum ModelUpdatePlan {
                    ChangedRows(Vec<usize>),
                    PrefixAppended { old_len: usize, added: usize, changed_prefix: Vec<usize> },
                    FullReset,
                }
                let mut inner = st.list_model.inner.borrow_mut();
                let old_len = inner.items.len();
                let new_len = snapshot.items.len();
                let same_structure = old_len == new_len
                    && inner
                        .items
                        .iter()
                        .zip(snapshot.items.iter())
                        .all(|(a, b)| a.id == b.id);
                let is_prefix_append = !same_structure
                    && old_len > 0
                    && new_len > old_len
                    && inner
                        .items
                        .iter()
                        .zip(snapshot.items.iter().take(old_len))
                        .all(|(a, b)| a.id == b.id);
                let prev_sel = inner.selection.clone();
                let diff_prefix = |old_slice: &[ClipboardItemDto], new_slice: &[ClipboardItemDto]| {
                    let mut diff = Vec::new();
                    for (i, (a, b)) in old_slice.iter().zip(new_slice.iter()).enumerate() {
                        if a.pinned != b.pinned
                            || a.preview != b.preview
                            || a.group_id != b.group_id
                            || a.copy_count != b.copy_count
                            || a.updated_at != b.updated_at
                            || a.char_count != b.char_count
                            || a.has_rich_text != b.has_rich_text
                            || a.color_hex != b.color_hex
                            || a.source_app != b.source_app
                            || a.kind != b.kind
                        {
                            diff.push(i);
                        }
                    }
                    diff
                };

                let base_plan = if same_structure {
                    ModelUpdatePlan::ChangedRows(diff_prefix(&inner.items, &snapshot.items))
                } else if is_prefix_append {
                    ModelUpdatePlan::PrefixAppended {
                        old_len,
                        added: new_len - old_len,
                        changed_prefix: diff_prefix(&inner.items, &snapshot.items[..old_len]),
                    }
                } else {
                    ModelUpdatePlan::FullReset
                };

                inner.items = snapshot.items;
                inner.selection = prune_selection_state(&prev_sel, &ordered);
                let inner_mut = &mut *inner;
                let follow_row = crate::pin_order::apply_pending_focus_id(&inner_mut.items, &mut inner_mut.selection, &mut st.pin_order.pending_focus_item_id);
                let sel_changed = inner.selection != prev_sel;
                let final_plan = match base_plan {
                    ModelUpdatePlan::ChangedRows(diff) if !sel_changed => (0u8, diff, 0usize, 0usize),
                    ModelUpdatePlan::ChangedRows(_) => (0u8, (0..inner.items.len()).collect(), 0usize, 0usize),
                    ModelUpdatePlan::PrefixAppended { old_len: ol, added, changed_prefix } if !sel_changed => (1u8, changed_prefix, ol, added),
                    ModelUpdatePlan::PrefixAppended { old_len: ol, added, .. } => (1u8, (0..ol).collect(), ol, added),
                    ModelUpdatePlan::FullReset => (2u8, Vec::new(), 0usize, 0usize),
                };
                (inner.selection.selected_ids.len(), final_plan, follow_row)
            };
            match update_plan {
                (0u8, rows, _, _) => if !rows.is_empty() { st.list_model.notify_rows_changed(&rows); },
                (1u8, changed_prefix, old_len, added) => {
                    if !changed_prefix.is_empty() { st.list_model.notify_rows_changed(&changed_prefix); }
                    st.list_model.notify_rows_added(old_len, added);
                }
                _ => st.list_model.reset_all(),
            }
            let show_toggle = st.filter_kind != "pinned" && (st.settings.hide_pinned_in_other_categories || st.pinned_count > 0);
            let has_clearable = st.total_count > st.pinned_count;
            Some((st.total_count, sel_cnt, show_toggle, has_clearable, st.locale.clone(), follow_row))
        })
        .flatten();

        if let (Some((total, sel_cnt, show_toggle, has_clearable, locale, follow_row)), Some(w)) = (info, clone_window()) {
            w.set_is_loading(false);
            w.set_show_hide_pinned_toggle(show_toggle);
            w.set_has_clearable_items(has_clearable);
            if !has_clearable { w.set_clear_history_confirm(false); }
            w.global::<I18nStrings>().set_total_count_text(SharedString::from(locale.tr_fmt("totalCountBadge", &[("count", &total.to_string())])));
            crate::pin_order::sync_can_reorder_pinned(&w);
            if let Some(row) = follow_row { w.invoke_scroll_list_to_row(row as i32); }
            sync_selection_bar_to_window(&w, &locale, sel_cnt);
            sync_detail_pane_to_window(&w);
            crate::trash_ops::sync_trash_badge_to_window(&w);
        }
    });
}

pub fn upsert_app_meta(entries: HashMap<String, AppMetaDto>) {
    if entries.is_empty() || !RUNTIME_STARTED.load(Ordering::Acquire) {
        return;
    }
    let _ = slint::invoke_from_event_loop(move || {
        if let Ok(g) = global_media_cache().lock() {
            if let Some(mc) = g.as_ref() {
                if let Ok(mut cache) = mc.lock() {
                    for (k, v) in entries {
                        cache.upsert_app_meta(k, v.name, v.icon_data_url);
                    }
                }
            }
        }
        with_state(|st| st.list_model.notify_all_rows_changed());
        if let Some(w) = clone_window() {
            sync_detail_pane_to_window(&w);
        }
    });
}

pub fn set_groups(snapshot: GroupsSnapshotDto) {
    if !RUNTIME_STARTED.load(Ordering::Acquire) {
        return;
    }
    let _ = slint::invoke_from_event_loop(move || {
        with_state(|st| {
            let map: HashMap<String, String> = snapshot
                .groups
                .iter()
                .map(|g| (g.id.clone(), g.name.clone()))
                .collect();
            st.groups = snapshot.groups;
            if let Some(active_gid) = snapshot.active_group_id {
                st.active_group_id = active_gid;
            } else if !st.active_group_id.is_empty()
                && !st.groups.iter().any(|g| g.id == st.active_group_id)
            {
                st.active_group_id.clear();
            }
            st.list_model.inner.borrow_mut().group_names = map;
            st.list_model.notify_all_rows_changed();
        });
        if let Some(w) = clone_window() {
            sync_groups_to_window(&w);
            sync_detail_pane_to_window(&w);
        }
    });
}

pub fn set_item_detail(item_id: u64, item: ClipboardItemDto) {
    if !RUNTIME_STARTED.load(Ordering::Acquire) {
        return;
    }
    let _ = slint::invoke_from_event_loop(move || {
        let should_sync = with_state(|st| {
            if let Some(t) = item.text {
                if st.detail_texts.len() >= 64 { st.detail_texts.clear(); }
                st.detail_texts.insert(item_id, t);
            }
            if item.has_sidecar { if st.detail_sidecar_ids.len() >= 128 { st.detail_sidecar_ids.clear(); } st.detail_sidecar_ids.insert(item_id); } else { st.detail_sidecar_ids.remove(&item_id); }
            let inner = st.list_model.inner.borrow();
            inner
                .items
                .get(inner.selection.active_index)
                .map(|i| i.id == item_id)
                .unwrap_or(false)
        })
        .unwrap_or(false);
        if should_sync {
            if let Some(w) = clone_window() {
                sync_detail_pane_to_window(&w);
            }
        }
    });
}

pub fn set_queue_state(queue: QueueStateDto) {
    if !RUNTIME_STARTED.load(Ordering::Acquire) {
        return;
    }
    let _ = slint::invoke_from_event_loop(move || {
        let res = with_state(|st| {
            let mut pos_map = HashMap::new();
            for qi in &queue.items {
                if qi.history_id > 0 && qi.index >= queue.current_index {
                    pos_map
                        .entry(qi.history_id)
                        .or_insert(qi.index - queue.current_index + 1);
                }
            }
            st.queue_state = queue.clone();
            st.list_model.inner.borrow_mut().queue_positions = pos_map;
            st.list_model.notify_all_rows_changed();
            (st.locale.clone(), st.settings.clone())
        });
        if let (Some((locale, settings)), Some(w)) = (res, clone_window()) {
            sync_queue_bar_to_window(&w, &locale, &settings, &queue);
        }
    });
}

pub fn set_settings(mut settings: SettingsPayload) {
    if !RUNTIME_STARTED.load(Ordering::Acquire) {
        return;
    }
    settings.list_density = normalize_list_density(&settings.list_density).to_string();
    settings.list_density_by_category =
        sanitize_density_by_category(&settings.list_density_by_category);
    if settings.remember_density_per_category {
        settings.density_scope_hint_dismissed = true;
    }
    let _ = slint::invoke_from_event_loop(move || {
        let res = with_state(|st| {
            let prev_density = resolve_effective_list_density(&st.settings, &st.filter_kind);
            st.settings = settings.clone();
            if !should_show_density_scope_hint(&st.settings) {
                st.density_scope_hint_visible = false;
            }
            let effective_density = resolve_effective_list_density(&st.settings, &st.filter_kind);
            let active_idx = st.list_model.inner.borrow().selection.active_index;
            let show_toggle = st.filter_kind != "pinned"
                && (st.settings.hide_pinned_in_other_categories || st.pinned_count > 0);
            (
                st.locale.clone(),
                st.queue_state.clone(),
                show_toggle,
                effective_density,
                prev_density != effective_density,
                active_idx,
                st.density_scope_hint_visible,
            )
        });
        if let (
            Some((
                locale,
                queue,
                show_toggle,
                effective_density,
                density_changed,
                active_idx,
                hint_visible,
            )),
            Some(w),
        ) = (res, clone_window())
        {
            w.set_single_click_paste(settings.single_click_paste);
            w.set_list_density(SharedString::from(effective_density));
            w.set_remember_density_per_category(settings.remember_density_per_category);
            w.set_density_scope_hint_visible(hint_visible);
            if density_changed {
                w.invoke_scroll_list_to_row(active_idx as i32);
            }
            w.set_show_preview_pane(settings.show_preview_pane);
            w.set_minimal_mode(settings.minimal_mode);
            w.set_hide_pinned_active(settings.hide_pinned_in_other_categories);
            w.set_show_hide_pinned_toggle(show_toggle);
            let pin_img_label = if settings.pin_paste_hotkey.trim().is_empty() {
                locale.tr("actionPinImage")
            } else {
                locale.tr_fmt(
                    "actionPinImageWithShortcut",
                    &[("shortcut", settings.pin_paste_hotkey.trim())],
                )
            };
            w.set_detail_pin_image_label(SharedString::from(pin_img_label));
            sync_queue_bar_to_window(&w, &locale, &settings, &queue);
            crate::trash_ops::sync_trash_settings(&w, settings.trash_retention_days);
        }
    });
}

pub fn set_window_state(ws: WindowStatePayload) {
    if !RUNTIME_STARTED.load(Ordering::Acquire) {
        return;
    }
    let _ = slint::invoke_from_event_loop(move || {
        let (dark, toast_msg) = with_state(|st| {
            st.window_state = ws.clone();
            let toast = if st.pending_fixed_toast {
                st.pending_fixed_toast = false;
                Some(st.locale.tr(if ws.fixed_locked {
                    "fixPlacement"
                } else {
                    "unfixPlacement"
                }))
            } else {
                None
            };
            (st.dark, toast)
        })
        .unwrap_or((false, None));
        if let Some(w) = clone_window() {
            w.set_is_pinned(ws.pinned);
            w.set_is_maximized(ws.maximized);
            w.set_fixed_locked(ws.fixed_locked);
            w.set_bounds_locked(ws.lock_bounds);
            w.set_size_locked(ws.size_locked);
            if let Some(hwnd) = extract_win32_hwnd(w.window()) {
                set_window_maximized(hwnd, ws.maximized);
                apply_popup_chrome(hwnd, dark, 12, ws.maximized);
            }
            if let Some(msg) = toast_msg {
                if !msg.is_empty() {
                    show_transient_toast(&w, msg);
                }
            }
        }
    });
}

pub fn apply_bounds(left: i32, top: i32, right: i32, bottom: i32, maximized: bool) {
    if !RUNTIME_STARTED.load(Ordering::Acquire) {
        return;
    }
    let _ = slint::invoke_from_event_loop(move || {
        let Some(w) = clone_window() else { return };
        let (dark, pinned) = with_state(|st| {
            st.window_state.maximized = maximized;
            (st.dark, st.window_state.pinned)
        })
        .unwrap_or((false, false));
        w.set_is_maximized(maximized);
        if let Some(hwnd) = extract_win32_hwnd(w.window()) {
            if maximized {
                set_window_maximized(hwnd, true);
                apply_popup_chrome(hwnd, dark, 12, true);
            } else {
                if is_window_maximized(hwnd) {
                    set_window_maximized(hwnd, false);
                }
                let w_px = (right - left).max(300) as u32;
                let h_px = (bottom - top).max(240) as u32;
                w.window().set_size(slint::PhysicalSize::new(w_px, h_px));
                apply_window_rect_two_stage(hwnd, left, top, right, bottom, pinned || !w.get_window_focused());
                apply_popup_chrome(hwnd, dark, 12, false);
            }
        }
    });
}

pub fn focus_search() {
    if !RUNTIME_STARTED.load(Ordering::Acquire) {
        return;
    }
    let _ = slint::invoke_from_event_loop(|| {
        if let Some(w) = clone_window() {
            if let Some(hwnd) = extract_win32_hwnd(w.window()) {
                activate_window_for_typing(hwnd);
            }
            w.invoke_focus_search();
        }
    });
}

pub fn set_no_activate(no_activate: bool) {
    // 入口即同步原子状态位，避免宿主紧接着 SetForegroundWindow 引发跨线程 WM_ACTIVATE 竞态
    set_no_activate_flag(no_activate);
    if !RUNTIME_STARTED.load(Ordering::Acquire) {
        return;
    }
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(w) = clone_window() {
            if let Some(hwnd) = extract_win32_hwnd(w.window()) {
                set_no_activate_mode(hwnd, no_activate);
            }
        }
    });
}

pub fn set_topmost(topmost: bool) {
    if !RUNTIME_STARTED.load(Ordering::Acquire) {
        return;
    }
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(w) = clone_window() {
            if let Some(hwnd) = extract_win32_hwnd(w.window()) {
                set_window_topmost(hwnd, topmost);
            }
        }
    });
}

pub fn dispatch_nav_key(nav: NavKeyPayload) {
    if !RUNTIME_STARTED.load(Ordering::Acquire) {
        return;
    }
    let _ = slint::invoke_from_event_loop(move || {
        let key = if nav.key == "AltDigit" && (1..=9).contains(&nav.digit) {
            format!("AltDigit:{}", nav.digit)
        } else {
            nav.key
        };
        handle_keyboard_command(&key, key.starts_with("AltDigit:"), false, nav.shift);
    });
}

pub fn notify_drag_ended() {
    if !RUNTIME_STARTED.load(Ordering::Acquire) {
        return;
    }
    let _ = slint::invoke_from_event_loop(|| {
        finish_drag_ui_state();
    });
}

pub fn show_toast(msg: String) {
    if !RUNTIME_STARTED.load(Ordering::Acquire) {
        return;
    }
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(w) = clone_window() {
            show_transient_toast(&w, msg);
        }
    });
}

pub fn is_visible() -> bool {
    if !RUNTIME_VISIBLE.load(Ordering::Acquire) {
        return false;
    }
    let raw = win32_host::active_hwnd();
    if raw == 0 {
        return true;
    }
    is_window_visible(HWND(raw as *mut std::ffi::c_void))
}

pub fn get_hwnd() -> isize {
    win32_host::active_hwnd()
}

pub fn diagnostics_json() -> String {
    let (thumbs, max_thumbs, skipped_stale, icons) = global_media_cache()
        .lock()
        .ok()
        .and_then(|g| {
            g.as_ref().and_then(|mc| {
                mc.lock().ok().map(|c| {
                    (
                        c.thumb_count(),
                        c.max_thumbs(),
                        c.skipped_stale_thumbs(),
                        c.icon_count(),
                    )
                })
            })
        })
        .unwrap_or((0, 0, 0, 0));
    let snap = DiagnosticsSnapshot {
        last_show_us: LAST_SHOW_US.load(Ordering::Acquire),
        cold_init_us: COLD_INIT_US.load(Ordering::Acquire),
        font_decode_us: FONT_DECODE_US.load(Ordering::Acquire),
        noto_sc_loaded: NOTO_SC_LOADED.load(Ordering::Acquire),
        thumb_cache_entries: thumbs,
        max_thumb_entries: max_thumbs,
        skipped_stale_thumbs: skipped_stale,
        icon_cache_entries: icons,
        native_drag_triggers: NATIVE_DRAG_TRIGGERS.load(Ordering::Acquire),
        visible: is_visible(),
        hwnd: get_hwnd(),
    };
    serde_json::to_string(&snap).unwrap_or_else(|_| "{}".to_string())
}

#[cfg(test)]
#[path = "ui_runtime_tests.rs"]
mod tests;
