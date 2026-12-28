// ─────────────────────────────────────────────────────────────────────────────
// views/clipboard/mod.rs — Tools3000 纯原生 GPUI 0.3 剪贴板悬浮面板状态根与根布局
//
// 零 Slint 架构（全部模块严格 <= 1500 行）：
//   - `mod.rs`：状态根、色板、`new()`、Win32 sink 绑定、基础 getter 与 `Render`；
//   - `ipc_handlers.rs`：下行 IPC 消费、媒体解码回流、缓存修剪与诊断快照；
//   - `actions.rs`：过滤/分组/回收站/多选/拖拽/置顶排序/悬停/键盘与 Win32 本地事件；
//   - `header_bars.rs` / `list_pane.rs` / `detail_pane.rs` / `overlays.rs`：纯原生视图树；
//   - `role_host.rs` / `win32_bridge.rs` / `native_drag.rs` / `image_handles.rs`：宿主与桥接层。
// ─────────────────────────────────────────────────────────────────────────────

pub mod actions;
pub mod detail_pane;
pub mod header_bars;
pub mod image_handles;
pub mod ipc_handlers;
pub mod list_pane;
pub mod native_drag;
pub mod overlays;
pub mod role_host;
pub mod win32_bridge;

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, hsla, px, App, AppContext as _, Context, Entity, FocusHandle, Focusable, Hsla,
    InteractiveElement as _, IntoElement, MouseButton, MouseMoveEvent, MouseUpEvent,
    ParentElement as _, Render, Styled as _, Subscription, Window,
};
use serde_json::json;
use t3k_clipboard_ui_core::a11y_theme::{
    resolve_clipboard_accent_color, resolve_clipboard_effective_ui_scale, ClipboardA11yTokens,
    Rgba8,
};
use t3k_clipboard_ui_core::domain::ParsedFileEntry;
use t3k_clipboard_ui_core::hover_preview::{
    is_hover_preview_blocked_by_overlay, HoverPreviewState,
};
use t3k_clipboard_ui_core::i18n::LocaleBundle;
use t3k_clipboard_ui_core::media::{DecodedMediaResult, MediaCache, SharedMediaCache};
use t3k_clipboard_ui_core::pin_drag_out::PinDragTrigger;
use t3k_clipboard_ui_core::pin_order::{density_row_height_logical, PinOrderUiState};
use t3k_clipboard_ui_core::protocol::{
    resolve_effective_list_density, ClipboardItemDto, GroupDto, QueueStateDto, SettingsPayload,
};
use t3k_clipboard_ui_core::scroll_pool::ScrollFreezeState;
use t3k_clipboard_ui_core::selection::SelectionState;
use t3k_clipboard_ui_core::state_helpers::{
    resolve_clamped_active_index, should_show_hide_pinned_toggle, GroupWheelAccumulator,
};
use t3k_clipboard_ui_core::trash_ops::{
    format_trash_badge_text, format_trash_status_summary, format_undo_toast_text, TrashCoreState,
};
use t3k_clipboard_ui_core::win32_policy::LocalWin32Event;

use crate::i18n::h_dir;
use crate::theme_bridge::normalize_accent_id;

use self::image_handles::ClipboardImageHandleCache;
use self::native_drag::{
    build_native_drag_finished_payload, build_pin_drag_outcome_event, run_same_thread_ole_drag,
    run_same_thread_pin_drag_modal,
};
use self::role_host::{emit_clipboard_action, record_native_drag_trigger};

pub const SEARCH_DEBOUNCE_MS: u64 = 40;
pub const CLEAR_CONFIRM_TIMEOUT_MS: u64 = 3000;
pub const TOAST_DURATION_MS: u64 = 2000;
pub const MERGE_SEPARATORS: [&str; 3] = ["\n", "\n\n", " "];

/// 剪贴板 GPUI 专属实底色板（100% 对齐暗/亮双态与 WCAG AAA 高对比度令牌）
#[derive(Debug, Clone, Copy)]
pub struct ClipPalette {
    pub dark: bool,
    #[allow(dead_code)]
    pub high_contrast: bool,
    pub bg_base: Hsla,
    pub bg_surface: Hsla,
    pub bg_elevated: Hsla,
    pub card_bg: Hsla,
    pub card_hover_bg: Hsla,
    pub card_selected_bg: Hsla,
    pub text_primary: Hsla,
    pub text_secondary: Hsla,
    pub text_muted: Hsla,
    pub border_outer: Hsla,
    pub border_subtle: Hsla,
    pub border_strong: Hsla,
    pub accent: Hsla,
    pub accent_soft: Hsla,
    pub text_on_accent: Hsla,
    pub danger: Hsla,
    pub danger_soft: Hsla,
    #[allow(dead_code)]
    pub success: Hsla,
    pub warning: Hsla,
    pub warning_soft: Hsla,
}

#[inline]
pub fn rgba8_to_hsla(c: Rgba8) -> Hsla {
    let mut h = Hsla::from(gpui_kit::rgb(c.to_rgb_hex()));
    h.a = (c.a as f32) / 255.0;
    h
}

#[inline]
pub fn hex_to_hsla(hex: u32, alpha: f32) -> Hsla {
    let mut h = Hsla::from(gpui_kit::rgb(hex));
    h.a = alpha.clamp(0.0, 1.0);
    h
}

impl ClipPalette {
    pub fn build(dark: bool, accent_id: &str, high_contrast: bool) -> Self {
        let accent_rgb = resolve_clipboard_accent_color(accent_id, dark, high_contrast);
        let accent = rgba8_to_hsla(accent_rgb);
        if high_contrast {
            let t = ClipboardA11yTokens::for_high_contrast(dark);
            return Self {
                dark,
                high_contrast: true,
                bg_base: hex_to_hsla(t.bg_base, 1.0),
                bg_surface: hex_to_hsla(t.bg_surface, 1.0),
                bg_elevated: hex_to_hsla(t.bg_surface, 1.0),
                card_bg: hex_to_hsla(t.card_bg, 1.0),
                card_hover_bg: hex_to_hsla(t.bg_surface, 1.0),
                card_selected_bg: hex_to_hsla(t.bg_surface, 1.0),
                text_primary: hex_to_hsla(t.text_primary, 1.0),
                text_secondary: hex_to_hsla(t.text_secondary, 1.0),
                text_muted: hex_to_hsla(t.text_muted, 1.0),
                border_outer: hex_to_hsla(t.border_outer, 1.0),
                border_subtle: hex_to_hsla(t.border_subtle, 1.0),
                border_strong: hex_to_hsla(t.border_strong, 1.0),
                accent,
                accent_soft: hsla(accent.h, accent.s, accent.l, 0.22),
                text_on_accent: hex_to_hsla(t.text_on_accent, 1.0),
                danger: hex_to_hsla(t.danger, 1.0),
                danger_soft: hex_to_hsla(t.danger, 0.20),
                success: hex_to_hsla(t.success, 1.0),
                warning: hex_to_hsla(t.warning, 1.0),
                warning_soft: hex_to_hsla(t.warning, 0.22),
            };
        }

        if dark {
            Self {
                dark: true,
                high_contrast: false,
                bg_base: hex_to_hsla(0x111216, 1.0),
                bg_surface: hex_to_hsla(0x0B0C0F, 1.0),
                bg_elevated: hex_to_hsla(0x1C1E26, 1.0),
                card_bg: hex_to_hsla(0x17191F, 1.0),
                card_hover_bg: hex_to_hsla(0x1E212A, 1.0),
                card_selected_bg: hsla(accent.h, accent.s, accent.l, 0.18),
                text_primary: hex_to_hsla(0xF3F4F6, 1.0),
                text_secondary: hex_to_hsla(0xB4BAC8, 1.0),
                text_muted: hex_to_hsla(0x8B93A4, 1.0),
                border_outer: hex_to_hsla(0x2B303D, 1.0),
                border_subtle: hex_to_hsla(0x222632, 1.0),
                border_strong: hex_to_hsla(0x3A4152, 1.0),
                accent,
                accent_soft: hsla(accent.h, accent.s, accent.l, 0.20),
                text_on_accent: hex_to_hsla(0xFFFFFF, 1.0),
                danger: hex_to_hsla(0xF87171, 1.0),
                danger_soft: hex_to_hsla(0xEF4444, 0.18),
                success: hex_to_hsla(0x34D399, 1.0),
                warning: hex_to_hsla(0xFBBF24, 1.0),
                warning_soft: hex_to_hsla(0xF59E0B, 0.18),
            }
        } else {
            Self {
                dark: false,
                high_contrast: false,
                bg_base: hex_to_hsla(0xFAFAFA, 1.0),
                bg_surface: hex_to_hsla(0xF2F3F5, 1.0),
                bg_elevated: hex_to_hsla(0xFFFFFF, 1.0),
                card_bg: hex_to_hsla(0xFFFFFF, 1.0),
                card_hover_bg: hex_to_hsla(0xF4F6FA, 1.0),
                card_selected_bg: hsla(accent.h, accent.s, accent.l, 0.11),
                text_primary: hex_to_hsla(0x111827, 1.0),
                text_secondary: hex_to_hsla(0x4B5563, 1.0),
                text_muted: hex_to_hsla(0x6B7280, 1.0),
                border_outer: hex_to_hsla(0xD4D8E0, 1.0),
                border_subtle: hex_to_hsla(0xE2E5EC, 1.0),
                border_strong: hex_to_hsla(0xCBD5E1, 1.0),
                accent,
                accent_soft: hsla(accent.h, accent.s, accent.l, 0.12),
                text_on_accent: hex_to_hsla(0xFFFFFF, 1.0),
                danger: hex_to_hsla(0xDC2626, 1.0),
                danger_soft: hex_to_hsla(0xEF4444, 0.12),
                success: hex_to_hsla(0x059669, 1.0),
                warning: hex_to_hsla(0xD97706, 1.0),
                warning_soft: hex_to_hsla(0xF59E0B, 0.14),
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ContextMenuState {
    pub open: bool,
    pub x: f32,
    pub y: f32,
    pub row: isize,
    pub item_id: u64,
    pub has_rich: bool,
    pub pinned: bool,
    pub can_pin_screen: bool,
    pub is_image: bool,
    pub show_pin_order: bool,
    pub can_pin_top: bool,
    pub can_pin_up: bool,
    pub can_pin_down: bool,
}

#[derive(Debug, Clone)]
pub struct PendingCardDrag {
    pub row: usize,
    pub item_id: u64,
    pub start_x: f32,
    pub start_y: f32,
    pub trigger: Option<PinDragTrigger>,
}

#[derive(Debug, Clone)]
pub struct HoverTooltipState {
    pub text: String,
    pub x: f32,
    pub y: f32,
}

pub struct ClipboardAppView {
    pub focus_handle: FocusHandle,
    pub blobs_dir: PathBuf,
    pub media_cache: SharedMediaCache,
    pub local_win32_tx: mpsc::Sender<LocalWin32Event>,
    pub image_handles: ClipboardImageHandleCache,

    pub dark: bool,
    pub accent_id: String,
    pub high_contrast: bool,
    pub dpi: u32,
    pub user_ui_scale: f32,
    pub effective_ui_scale: f32,
    pub locale: LocaleBundle,

    pub visible: bool,
    pub window_focused: bool,
    pub ime_composing: bool,
    pub pinned: bool,
    pub maximized: bool,
    pub fixed_locked: bool,
    pub bounds_locked: bool,
    pub size_locked: bool,
    pub split_ratio: f32,
    pub splitting_drag: bool,
    pub show_epoch: u64,
    pub window_width: f32,
    pub window_height: f32,

    pub settings: SettingsPayload,
    pub items: Vec<ClipboardItemDto>,
    pub total_count: u64,
    pub matched_count: u64,
    pub pinned_count: u64,
    pub is_loading: bool,
    pub query_seq: u64,

    pub search_query: String,
    pub search_debounce_gen: u64,
    pub filter_kind: String,
    pub groups: Vec<GroupDto>,
    pub active_group_id: String,
    pub creating_group: bool,
    pub renaming_group_id: String,
    pub group_wheel_acc: GroupWheelAccumulator,
    pub queue_state: QueueStateDto,
    pub selection: SelectionState,
    pub multi_select_mode: bool,
    pub merge_sep_index: usize,
    pub trash: TrashCoreState,
    pub density_scope_hint_visible: bool,
    pub clear_history_confirm: bool,
    pub clear_confirm_gen: u64,

    pub list_scroll_y: f32,
    pub list_viewport_h: f32,
    pub list_viewport_w: f32,
    pub list_hover_row: Option<usize>,
    pub scrollbar_hovered: bool,
    pub scrollbar_dragging: bool,
    pub scrollbar_grab_offset: f32,
    pub scroll_freeze: ScrollFreezeState,
    pub hover_preview: HoverPreviewState,
    pub pin_order: PinOrderUiState,
    pub dragging_card: bool,
    pub pending_card_drag: Option<PendingCardDrag>,
    pub last_click_row: Option<(usize, Instant)>,

    pub detail_item: Option<ClipboardItemDto>,
    pub detail_file_entries: Vec<ParsedFileEntry>,
    pub detail_file_probe_gen: u64,
    pub detail_is_editing: bool,

    pub ctx_menu: ContextMenuState,
    pub group_picker_mode: i32,
    pub editing_note_item_id: u64,
    pub toast_text: String,
    pub toast_gen: u64,
    pub tooltip: Option<HoverTooltipState>,

    pub search_input: Entity<InputState>,
    pub new_group_input: Entity<InputState>,
    pub rename_group_input: Entity<InputState>,
    pub note_input: Entity<InputState>,
    pub detail_editor: Entity<TextareaState>,
    pub detail_viewer: Entity<TextareaState>,
    pub detail_viewer_synced_id: u64,
    pub detail_viewer_synced_text: String,
    pub last_synced_lang_tag: String,
    _subscriptions: Vec<Subscription>,
}

pub fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl ClipboardAppView {
    pub fn new(
        blobs_dir: PathBuf,
        max_thumbs: usize,
        initial_dark: bool,
        initial_accent: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (media_tx, media_rx) = mpsc::channel::<DecodedMediaResult>();
        let mut mc = MediaCache::new(
            blobs_dir.clone(),
            Arc::new(move |res| {
                let _ = media_tx.send(res);
            }),
        );
        mc.set_max_thumbs(max_thumbs);
        let media_cache = Arc::new(Mutex::new(mc));
        let media_rx = Arc::new(Mutex::new(media_rx));

        let (local_tx, local_rx) = mpsc::channel::<LocalWin32Event>();
        let local_rx = Arc::new(Mutex::new(local_rx));

        let locale = LocaleBundle::new("zh-CN", None, HashMap::new());
        let search_ph = locale.tr("searchPlaceholder");
        let group_ph = locale.tr("newGroupPlaceholder");
        let note_ph = locale.tr("notePlaceholder");

        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder(search_ph));
        let new_group_input = cx.new(|cx| InputState::new(window, cx).placeholder(group_ph));
        let rename_group_input = cx.new(|cx| InputState::new(window, cx));
        let note_input = cx.new(|cx| InputState::new(window, cx).placeholder(note_ph));
        let detail_editor = cx.new(|cx| TextareaState::new(window, cx));
        let detail_viewer = cx.new(|cx| TextareaState::new(window, cx));

        let mut subs = Vec::new();
        subs.push(cx.subscribe_in(
            &search_input,
            window,
            |this, state, ev: &InputEvent, _win, cx| match ev {
                InputEvent::Change => {
                    let q = state.read(cx).value().to_string();
                    this.on_search_text_changed(q, cx);
                }
                InputEvent::Focus => {
                    this.request_interactive_focus();
                }
                InputEvent::PressEnter { .. } => {
                    this.activate_selected_item(None, cx);
                }
                _ => {}
            },
        ));
        subs.push(cx.subscribe_in(
            &new_group_input,
            window,
            |this, state, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    let name = state.read(cx).value().to_string();
                    this.submit_create_group(name, window, cx);
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &rename_group_input,
            window,
            |this, state, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    let name = state.read(cx).value().to_string();
                    this.submit_rename_group(name, window, cx);
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &note_input,
            window,
            |this, state, ev: &InputEvent, _win, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    let note = state.read(cx).value().to_string();
                    this.submit_editing_note(note, cx);
                }
            },
        ));

        let high_contrast = tools3000_win32_shell::runtime_capabilities().high_contrast;
        let sys_ts = tools3000_win32_shell::runtime_capabilities().text_scale_factor;
        let eff_scale = resolve_clipboard_effective_ui_scale(1.0, sys_ts);

        let view = Self {
            focus_handle: cx.focus_handle(),
            blobs_dir,
            media_cache,
            local_win32_tx: local_tx,
            image_handles: ClipboardImageHandleCache::new(max_thumbs),
            dark: initial_dark,
            accent_id: normalize_accent_id(&initial_accent).to_string(),
            high_contrast,
            dpi: 96,
            user_ui_scale: 1.0,
            effective_ui_scale: eff_scale,
            locale,
            visible: false,
            window_focused: false,
            ime_composing: false,
            pinned: false,
            maximized: false,
            fixed_locked: false,
            bounds_locked: false,
            size_locked: false,
            split_ratio: 0.56,
            splitting_drag: false,
            show_epoch: 0,
            window_width: 760.0,
            window_height: 560.0,
            settings: SettingsPayload::default(),
            items: Vec::new(),
            total_count: 0,
            matched_count: 0,
            pinned_count: 0,
            is_loading: false,
            query_seq: 0,
            search_query: String::new(),
            search_debounce_gen: 0,
            filter_kind: "all".to_string(),
            groups: Vec::new(),
            active_group_id: String::new(),
            creating_group: false,
            renaming_group_id: String::new(),
            group_wheel_acc: GroupWheelAccumulator::default(),
            queue_state: QueueStateDto::default(),
            selection: SelectionState::default(),
            multi_select_mode: false,
            merge_sep_index: 0,
            trash: TrashCoreState::default(),
            density_scope_hint_visible: false,
            clear_history_confirm: false,
            clear_confirm_gen: 0,
            list_scroll_y: 0.0,
            list_viewport_h: 420.0,
            list_viewport_w: 380.0,
            list_hover_row: None,
            scrollbar_hovered: false,
            scrollbar_dragging: false,
            scrollbar_grab_offset: 0.0,
            scroll_freeze: ScrollFreezeState::default(),
            hover_preview: HoverPreviewState::default(),
            pin_order: PinOrderUiState::default(),
            dragging_card: false,
            pending_card_drag: None,
            last_click_row: None,
            detail_item: None,
            detail_file_entries: Vec::new(),
            detail_file_probe_gen: 0,
            detail_is_editing: false,
            ctx_menu: ContextMenuState::default(),
            group_picker_mode: 0,
            editing_note_item_id: 0,
            toast_text: String::new(),
            toast_gen: 0,
            tooltip: None,
            search_input,
            new_group_input,
            rename_group_input,
            note_input,
            detail_editor,
            detail_viewer,
            detail_viewer_synced_id: 0,
            detail_viewer_synced_text: String::new(),
            last_synced_lang_tag: "zh-CN".to_string(),
            _subscriptions: subs,
        };

        let rx_media = Arc::clone(&media_rx);
        cx.spawn_in(window, async move |this, cx| loop {
            let rx_bg = Arc::clone(&rx_media);
            let batch = cx
                .background_executor()
                .spawn(async move {
                    let Ok(guard) = rx_bg.lock() else {
                        return Vec::new();
                    };
                    let Ok(first) = guard.recv() else {
                        return Vec::new();
                    };
                    let mut out = vec![first];
                    while let Ok(n) = guard.try_recv() {
                        out.push(n);
                    }
                    out
                })
                .await;
            if batch.is_empty() {
                break;
            }
            let updated = this.update(cx, |view, cx| {
                view.consume_decoded_media_batch(batch, cx);
            });
            if updated.is_err() {
                break;
            }
        })
        .detach();

        let rx_local = Arc::clone(&local_rx);
        cx.spawn_in(window, async move |this, cx| loop {
            let rx_bg = Arc::clone(&rx_local);
            let batch = cx
                .background_executor()
                .spawn(async move {
                    let Ok(guard) = rx_bg.lock() else {
                        return Vec::new();
                    };
                    let Ok(first) = guard.recv() else {
                        return Vec::new();
                    };
                    let mut out = vec![first];
                    while let Ok(n) = guard.try_recv() {
                        out.push(n);
                    }
                    out
                })
                .await;
            if batch.is_empty() {
                break;
            }
            let updated = this.update_in(cx, |view, window, cx| {
                for ev in batch {
                    view.handle_local_win32_event(ev, window, cx);
                }
            });
            if updated.is_err() {
                break;
            }
        })
        .detach();

        view
    }

    pub fn attach_win32_sinks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        win32_bridge::set_host_event_sink(Some(Rc::new(|method, payload| {
            emit_clipboard_action(method, payload);
        })));

        let local_tx = self.local_win32_tx.clone();
        win32_bridge::set_local_event_sink(Some(Rc::new(move |ev| {
            let _ = local_tx.send(ev);
        })));

        let weak_close = cx.entity().downgrade();
        let win_handle = window.window_handle();
        let app_async = cx.to_async();
        win32_bridge::set_close_request_sink(Some(Rc::new(move || {
            let hwnd = win32_bridge::active_hwnd();
            let _guard = win32_bridge::ScopedLocalHideGuard::enter();
            win32_bridge::force_hide_hwnd(hwnd, false);
            emit_clipboard_action(
                "hideWindow",
                json!({ "showEpoch": win32_bridge::current_show_epoch() }),
            );
            let weak = weak_close.clone();
            let mut async_cx = app_async.clone();
            let _ = async_cx.update_window(win_handle, |_, _, cx| {
                let _ = weak.update(cx, |v, cx| {
                    v.visible = false;
                    v.reset_ephemeral_ui_state();
                    cx.notify();
                });
            });
        })));

        let weak_drag = cx.entity().downgrade();
        let win_h_drag = window.window_handle();
        let app_drag = cx.to_async();
        win32_bridge::set_native_drag_sink(Some(Rc::new(move |hwnd, item_id, btn_down| {
            if !btn_down {
                return;
            }
            let item_and_dir: Option<(ClipboardItemDto, PathBuf)> = {
                let mut acx = app_drag.clone();
                acx.update_window(win_h_drag, |_, _, cx| {
                    weak_drag.upgrade().and_then(|ent| {
                        let v = ent.read(cx);
                        v.find_item_by_id(item_id)
                            .cloned()
                            .map(|it| (it, v.blobs_dir.clone()))
                    })
                })
                .ok()
                .flatten()
            };
            let Some((item, blobs_dir)) = item_and_dir else {
                return;
            };
            record_native_drag_trigger();
            emit_clipboard_action("nativeDragStarted", json!({ "id": item_id }));
            // 方案 A：恢复 GPUI 同线程原生 COM OLE DoDragDrop（含 AttachThreadInput、右键取消、全格式与 25+ 宿主智能落点粘贴）
            let outcome = run_same_thread_ole_drag(&item, &blobs_dir, hwnd);
            let mut finished_payload = build_native_drag_finished_payload(item_id, outcome);
            if let Some(obj) = finished_payload.as_object_mut() {
                obj.insert("sourceHwnd".to_string(), json!(hwnd.0 as isize));
            }
            emit_clipboard_action("nativeDragFinished", finished_payload);
            let mut acx = app_drag.clone();
            let _ = acx.update_window(win_h_drag, |_, _, cx| {
                let _ = weak_drag.update(cx, |v, cx| v.on_drag_ended(cx));
            });
        })));

        let weak_pin = cx.entity().downgrade();
        let win_h_pin = window.window_handle();
        let app_pin = cx.to_async();
        win32_bridge::set_pin_drag_sink(Some(Rc::new(
            move |hwnd, item_id, trigger_raw, btn_down| {
                if !btn_down {
                    return;
                }
                let Some(trigger) = PinDragTrigger::from_code(trigger_raw as i32) else {
                    return;
                };
                emit_clipboard_action(
                    "pinDragStarted",
                    json!({ "id": item_id, "triggerKind": trigger.as_u32() }),
                );
                let outcome = run_same_thread_pin_drag_modal(hwnd, trigger);
                let (method, payload) = build_pin_drag_outcome_event(item_id, trigger, outcome);
                emit_clipboard_action(method, payload);
                let mut acx = app_pin.clone();
                let _ = acx.update_window(win_h_pin, |_, _, cx| {
                    let _ = weak_pin.update(cx, |v, cx| v.on_drag_ended(cx));
                });
            },
        )));
    }

    pub fn palette(&self) -> ClipPalette {
        ClipPalette::build(self.dark, &self.accent_id, self.high_contrast)
    }

    pub fn is_rtl(&self) -> bool {
        self.locale.is_rtl
    }

    pub fn tr(&self, key: &str) -> String {
        self.locale.tr(key)
    }

    pub fn tr_fmt(&self, key: &str, pairs: &[(&str, &str)]) -> String {
        self.locale.tr_fmt(key, pairs)
    }

    #[inline]
    pub fn sc(&self, base: f32) -> f32 {
        (base * self.effective_ui_scale).round().max(1.0)
    }

    pub fn effective_density(&self) -> &'static str {
        resolve_effective_list_density(&self.settings, &self.filter_kind)
    }

    pub fn row_height_px(&self) -> f32 {
        density_row_height_logical(self.effective_density(), self.effective_ui_scale)
    }

    pub fn show_preview_pane_effective(&self) -> bool {
        self.settings.show_preview_pane
            && !self.settings.minimal_mode
            && self.window_width > 540.0
    }

    /// 精确动态计算列表区上方的全部顶栏/筛选/引导/回收站/分组/队列/批量栏高度（消除滚动条与置顶拖拽 Y 偏移）
    pub fn compute_top_chrome_height_px(&self) -> f32 {
        let mut top = self.sc(48.0); // 顶栏
        if !self.settings.minimal_mode && !self.trash.trash_mode {
            top += self.sc(38.0); // 筛选栏
        }
        if self.density_scope_hint_visible && !self.trash.trash_mode && !self.settings.minimal_mode {
            top += self.sc(34.0); // #450 密度微引导条
        }
        if self.trash.trash_mode {
            top += self.sc(38.0); // 回收站横幅
        }
        if !self.trash.trash_mode
            && t3k_clipboard_ui_core::protocol::should_show_group_bar(
                self.groups.len(),
                self.creating_group,
                &self.active_group_id,
            )
        {
            let editing_group = self.creating_group || !self.renaming_group_id.is_empty();
            top += self.sc(if self.settings.minimal_mode {
                if editing_group { 34.0 } else { 28.0 }
            } else {
                38.0
            });
        }
        if self.queue_state.active && !self.trash.trash_mode {
            top += self.sc(if self.queue_state.items.is_empty() {
                38.0
            } else {
                72.0
            });
        }
        if !self.selection.selected_ids.is_empty() && !self.trash.trash_mode {
            top += self.sc(38.0);
        }
        top
    }

    pub fn compute_footer_height_px(&self) -> f32 {
        if self.settings.minimal_mode {
            0.0
        } else if self.window_width < 660.0 {
            self.sc(52.0)
        } else {
            self.sc(34.0)
        }
    }

    pub fn is_typing_in_editor(&self) -> bool {
        self.detail_is_editing
            || self.creating_group
            || !self.renaming_group_id.is_empty()
            || self.editing_note_item_id != 0
    }

    pub fn overlay_blocks_hover_preview(&self) -> bool {
        is_hover_preview_blocked_by_overlay(
            self.ctx_menu.open,
            self.group_picker_mode,
            self.editing_note_item_id != 0,
        )
    }

    pub fn find_item_by_id(&self, id: u64) -> Option<&ClipboardItemDto> {
        if let Some(d) = self.detail_item.as_ref().filter(|d| d.id == id) {
            return Some(d);
        }
        self.items.iter().find(|it| it.id == id)
    }

    pub fn active_item(&self) -> Option<&ClipboardItemDto> {
        let idx = resolve_clamped_active_index(self.selection.active_index, self.items.len())?;
        self.items.get(idx)
    }

    pub fn group_name_by_id(&self, gid: &str) -> String {
        if gid.is_empty() {
            return String::new();
        }
        self.groups
            .iter()
            .find(|g| g.id == gid)
            .map(|g| g.name.clone())
            .unwrap_or_default()
    }

    pub fn queue_badge_for_item(&self, item_id: u64) -> String {
        if !self.queue_state.active {
            return String::new();
        }
        self.queue_state
            .items
            .iter()
            .find(|q| q.history_id == item_id && !q.is_done)
            .map(|q| format!("Q{}", q.index + 1))
            .unwrap_or_default()
    }

    pub fn app_display_name(&self, raw_source_app: &str) -> String {
        if raw_source_app.trim().is_empty() {
            return String::new();
        }
        self.media_cache
            .lock()
            .map(|mc| mc.app_display_name(raw_source_app))
            .unwrap_or_else(|_| {
                t3k_clipboard_ui_core::domain::fallback_app_display_name(raw_source_app)
            })
    }
}

impl Focusable for ClipboardAppView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for ClipboardAppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let wb = window.bounds();
        let w = f32::from(wb.size.width).max(380.0);
        let h = f32::from(wb.size.height).max(360.0);
        self.window_width = w;
        self.window_height = h;

        // 保持详情只读可划词文本域与当前选中文本同步
        if let Some(item) = self.detail_item.as_ref().filter(|i| i.kind == "text") {
            let raw_text = item
                .text
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(item.preview.as_str());
            if self.detail_viewer_synced_id != item.id
                || self.detail_viewer_synced_text != raw_text
            {
                let owned = raw_text.to_string();
                self.detail_viewer_synced_id = item.id;
                self.detail_viewer_synced_text = owned.clone();
                self.detail_viewer
                    .update(cx, |state, cx| state.set_value(owned, window, cx));
            }
        }

        let pal = self.palette();
        let show_preview = self.show_preview_pane_effective();
        let split_w = if show_preview {
            (w * self.split_ratio.clamp(0.34, 0.72)).round()
        } else {
            w
        };
        self.list_viewport_w = (split_w - 14.0).max(160.0);
        let top_chrome = self.compute_top_chrome_height_px();
        let footer_h = self.compute_footer_height_px();
        self.list_viewport_h = (h - top_chrome - footer_h).max(120.0);

        let show_hide_pinned = should_show_hide_pinned_toggle(
            &self.filter_kind,
            self.settings.hide_pinned_in_other_categories,
            self.pinned_count,
        );
        let trash_badge = format_trash_badge_text(self.trash.trash_count);
        let trash_summary = format_trash_status_summary(
            self.trash.trash_count,
            self.trash.retention_days,
            &self.locale,
        );
        let undo_text = format_undo_toast_text(self.trash.last_trashed_ids.len(), &self.locale);
        let rtl = self.is_rtl();

        div()
            .id("t3k-clipboard-root")
            .track_focus(&self.focus_handle)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(pal.bg_base)
            .text_color(pal.text_primary)
            .border_1()
            .border_color(pal.border_outer)
            .rounded(px(if self.maximized { 0.0 } else { 12.0 }))
            .overflow_hidden()
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _w, cx| {
                let mx = f32::from(ev.position.x);
                let my = f32::from(ev.position.y);
                if this.splitting_drag {
                    let next = (mx / this.window_width.max(380.0)).clamp(0.34, 0.72);
                    this.split_ratio = next;
                    cx.notify();
                    return;
                }
                if this.scrollbar_dragging {
                    let track_h = (this.list_viewport_h - 4.0).max(1.0);
                    let max_scroll = this.max_list_scroll_y();
                    if max_scroll > 0.0 {
                        let ratio = ((my - this.scrollbar_grab_offset) / track_h).clamp(0.0, 1.0);
                        this.list_scroll_y = ratio * max_scroll;
                        this.prefetch_visible_thumbs();
                        cx.notify();
                    }
                    return;
                }
                if this.pin_order.drag_source_row.is_some() {
                    let local_y = my - this.compute_top_chrome_height_px();
                    this.update_pin_reorder_drag(local_y, cx);
                    return;
                }
                if this.pending_card_drag.is_some() {
                    this.try_start_card_drag_on_move(mx, my, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _w, cx| {
                    if this.splitting_drag {
                        this.splitting_drag = false;
                        emit_clipboard_action(
                            "splitRatioChanged",
                            json!({ "ratio": this.split_ratio }),
                        );
                        cx.notify();
                    }
                    if this.scrollbar_dragging {
                        this.scrollbar_dragging = false;
                        cx.notify();
                    }
                    if this.pin_order.drag_source_row.is_some() {
                        this.commit_pin_reorder_drag(cx);
                    }
                    this.pending_card_drag = None;
                }),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(|this, _ev: &MouseUpEvent, _w, _cx| {
                    this.pending_card_drag = None;
                }),
            )
            .child(header_bars::render_top_bar(self, pal, &trash_badge, window, cx))
            .when(!self.settings.minimal_mode && !self.trash.trash_mode, |el| {
                el.child(header_bars::render_filter_bar(
                    self,
                    pal,
                    show_hide_pinned,
                    &trash_badge,
                    cx,
                ))
            })
            .when(
                self.density_scope_hint_visible && !self.trash.trash_mode && !self.settings.minimal_mode,
                |el| el.child(header_bars::render_density_scope_hint_bar(self, pal, cx)),
            )
            .when(self.trash.trash_mode, |el| {
                el.child(header_bars::render_trash_banner(self, pal, &trash_summary, cx))
            })
            .when(!self.trash.trash_mode, |el| {
                el.children(header_bars::render_group_bar_opt(self, pal, cx))
            })
            .when(self.queue_state.active && !self.trash.trash_mode, |el| {
                el.child(header_bars::render_queue_bar(self, pal, cx))
            })
            .when(
                !self.selection.selected_ids.is_empty() && !self.trash.trash_mode,
                |el| el.child(header_bars::render_batch_selection_bar(self, pal, cx)),
            )
            .child(
                h_dir()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .w_full()
                    .when(rtl, |r| r.flex_row_reverse())
                    .child(
                        div()
                            .h_full()
                            .w(if show_preview { px(split_w) } else { px(w) })
                            .min_w_0()
                            .flex_shrink_0()
                            .child(list_pane::render_list_pane(self, pal, cx)),
                    )
                    .when(show_preview, |row| {
                        row.child(
                            div()
                                .id("clip-split-divider")
                                .w(px(5.0))
                                .h_full()
                                .flex_shrink_0()
                                .cursor_col_resize()
                                .flex()
                                .justify_center()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.splitting_drag = true;
                                        cx.notify();
                                    }),
                                )
                                .child(div().w(px(1.0)).h_full().bg(pal.border_subtle)),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .bg(pal.bg_surface)
                                .child(detail_pane::render_detail_pane(self, pal, cx)),
                        )
                    }),
            )
            .when(!self.settings.minimal_mode, |el| {
                el.child(header_bars::render_footer_hints(self, pal, cx))
            })
            .children(overlays::render_all_overlays(self, pal, &undo_text, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_palette_high_contrast_uses_wcag_aaa_tokens() {
        let dark_hc = ClipPalette::build(true, "blue", true);
        assert!(dark_hc.high_contrast);
        assert_eq!(dark_hc.bg_base, hex_to_hsla(0x000000, 1.0));
        assert_eq!(dark_hc.text_primary, hex_to_hsla(0xFFFFFF, 1.0));

        let light_hc = ClipPalette::build(false, "violet", true);
        assert!(light_hc.high_contrast);
        assert_eq!(light_hc.bg_base, hex_to_hsla(0xFFFFFF, 1.0));
        assert_eq!(light_hc.text_primary, hex_to_hsla(0x000000, 1.0));
    }

    #[test]
    fn merge_separators_and_constants_match_contract() {
        assert_eq!(MERGE_SEPARATORS, ["\n", "\n\n", " "]);
        assert_eq!(SEARCH_DEBOUNCE_MS, 40);
        assert_eq!(CLEAR_CONFIRM_TIMEOUT_MS, 3000);
    }

    #[test]
    fn source_tree_clipboard_views_obey_icon_differentiation_464() {
        let overlays_src = include_str!("overlays.rs");
        let detail_src = include_str!("detail_pane.rs");
        let list_src = include_str!("list_pane.rs");
        // #464 图标语义分化永久守卫：编辑备注使用 file-pen-line，重新标注使用 pencil
        assert!(overlays_src.contains("file-pen-line"));
        assert!(overlays_src.contains("\"pencil\""));
        assert!(detail_src.contains("file-pen-line"));
        assert!(detail_src.contains("\"pencil\""));
        assert!(list_src.contains("\"pencil\""));
    }

    #[test]
    fn zero_group_filter_bar_entry_and_i18n_keys_are_valid() {
        let header_src = include_str!("header_bars.rs");
        // P0 0 分组死锁守卫：筛选栏必须包含无分组新建入口
        assert!(header_src.contains("clip-filter-new-group"));
        assert!(header_src.contains("folder-plus"));
        assert!(t3k_clipboard_ui_core::protocol::should_show_group_bar(0, true, ""));
        assert!(!t3k_clipboard_ui_core::protocol::should_show_group_bar(0, false, ""));

        // 5 处曾拼错的 i18n key 绝不可复燃，且所有修复后的 key 在中英文词典中均为非空真实译文
        for stale in [
            "hidePinnedToggle",
            "queuePasteNext",
            "batchSelectedCount",
            "batchEnqueueQueue",
            "actionSetGroup",
        ] {
            let tr_call = format!("tr(\"{stale}\")");
            let tr_fmt_call = format!("tr_fmt(\"{stale}\"");
            assert!(
                !header_src.contains(&tr_call) && !header_src.contains(&tr_fmt_call),
                "stale misspelled i18n key resurfaced: {stale}"
            );
        }
        assert!(header_src.contains("tr(\"queuePasteNextBtn\")"));
        let zh = LocaleBundle::new("zh-CN", Some(false), HashMap::new());
        let en = LocaleBundle::new("en-US", Some(false), HashMap::new());
        for key in [
            "hidePinnedBtn",
            "showPinnedBtn",
            "queuePasteNextBtn",
            "selectedCount",
            "selectAll",
            "sepNewline",
            "sepBlankLine",
            "sepSpace",
            "batchPasteQueue",
            "batchMoveToGroup",
            "fixPlacement",
            "unfixPlacement",
            "persistedBadge",
            "hintPlainText",
            "hintDragKey",
            "hintDragPaste",
        ] {
            assert!(!zh.tr(key).is_empty(), "zh-CN missing key {key}");
            assert!(!en.tr(key).is_empty(), "en-US missing key {key}");
        }
    }

    #[test]
    fn detail_pane_uses_readonly_ui_primitive_and_list_pane_has_three_densities() {
        let detail_src = include_str!("detail_pane.rs");
        assert!(detail_src.contains("t3k_textarea(&view.detail_viewer)"));
        assert!(detail_src.contains(".readonly(true)"));
        assert!(detail_src.contains("openImageViewer"));
        assert!(!detail_src.contains("Textarea::new("));

        let list_src = include_str!("list_pane.rs");
        assert!(list_src.contains("render_comfortable_card_body"));
        assert!(list_src.contains("render_standard_card_body"));
        assert!(list_src.contains("render_compact_card_body"));
        assert!(list_src.contains("file-pen-line"));
        assert!(list_src.contains("view.compute_top_chrome_height_px() + (row as f32) * rh"));

        let actions_src = include_str!("actions.rs");
        assert!(actions_src.contains("is_detail_viewer_focused"));

        let header_src = include_str!("header_bars.rs");
        assert!(header_src.contains("clip-filter-pills-scroll"));
    }
}
