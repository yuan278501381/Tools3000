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
pub mod drop_target_safety;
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
    ParentElement as _, Render, Styled as _, Subscription, Window, WindowBackgroundAppearance,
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
    resolve_effective_list_density, ClipboardItemDto, QueueStateDto, SettingsPayload,
};
use t3k_clipboard_ui_core::scroll_pool::{
    compute_virtual_scroll_window_f64, ScrollFreezeState, VIRTUAL_POOL_OVERSCAN_ROWS,
};
use t3k_clipboard_ui_core::selection::SelectionState;
use t3k_clipboard_ui_core::state_helpers::{
    resolve_clamped_active_index, should_show_hide_pinned_toggle,
};
use t3k_clipboard_ui_core::trash_ops::{
    format_trash_badge_text, format_trash_status_summary, format_undo_toast_text, TrashCoreState,
};
use t3k_clipboard_ui_core::viewport_cache::ClipboardViewportCache;
use t3k_clipboard_ui_core::win32_policy::LocalWin32Event;

use crate::i18n::h_dir;
use crate::responsive_primitives::{resolve_split_pane_layout, ContainerMetrics};
use crate::theme_bridge::{
    current_surface_material, desired_gpui_background_appearance, normalize_accent_id, GpuiPalette,
    SurfaceMaterial,
};

use self::image_handles::ClipboardImageHandleCache;
use self::native_drag::{
    build_native_drag_finished_payload_for_items, build_pin_drag_outcome_event,
    run_same_thread_ole_drag_items, run_same_thread_pin_drag_modal,
};
use self::role_host::{emit_clipboard_action, record_native_drag_trigger};

pub const SEARCH_DEBOUNCE_MS: u64 = 40;
pub const CLEAR_CONFIRM_TIMEOUT_MS: u64 = 3000;
pub const TOAST_DURATION_MS: u64 = 2000;
pub const MERGE_SEPARATORS: [&str; 3] = ["\n", "\n\n", " "];

/// 剪贴板 GPUI 专属光学色板（全面接入 5 档表面材质 + 6 宝石色 + 深浅双态 + WCAG AAA 高对比度令牌）
#[derive(Debug, Clone, Copy)]
pub struct ClipPalette {
    pub dark: bool,
    #[allow(dead_code)]
    pub high_contrast: bool,
    #[allow(dead_code)]
    pub material: SurfaceMaterial,
    #[allow(dead_code)]
    pub translucent_active: bool,
    pub bg_base: Hsla,
    pub bg_surface: Hsla,
    pub bg_elevated: Hsla,
    pub overlay_bg: Hsla,
    pub card_bg: Hsla,
    pub card_hover_bg: Hsla,
    pub card_active_bg: Hsla,
    pub card_selected_bg: Hsla,
    pub card_active_checked_bg: Hsla,
    pub card_active_rim: Hsla,
    pub card_checked_rim: Hsla,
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

/// 在不透明基色上按权重混合强调微染（结果 `alpha == 1.0`），
/// 确保内层同心圆角卡面绝不透穿外层主题色包边壳导致整卡染蓝压字。
#[inline]
fn blend_hsla_opaque(base: Hsla, tint: Hsla, weight: f32) -> Hsla {
    let b = gpui_kit::Rgba::from(base);
    let t = gpui_kit::Rgba::from(tint);
    let w = weight.clamp(0.0, 1.0);
    let inv = 1.0 - w;
    Hsla::from(gpui_kit::Rgba {
        r: (b.r * inv + t.r * w).clamp(0.0, 1.0),
        g: (b.g * inv + t.g * w).clamp(0.0, 1.0),
        b: (b.b * inv + t.b * w).clamp(0.0, 1.0),
        a: 1.0,
    })
}

impl ClipPalette {
    #[allow(dead_code)]
    pub fn build(dark: bool, accent_id: &str, high_contrast: bool) -> Self {
        Self::build_for_material(dark, accent_id, current_surface_material(), high_contrast)
    }

    /// 响应全站 5 档表面材质 (`mica` / `mica_alt` / `acrylic` / `solid` / `warm`) + 6 宝石色 + WCAG AAA 高对比度
    pub fn build_for_material(
        dark: bool,
        accent_id: &str,
        material: SurfaceMaterial,
        high_contrast: bool,
    ) -> Self {
        let accent_rgb = resolve_clipboard_accent_color(accent_id, dark, high_contrast);
        let accent = rgba8_to_hsla(accent_rgb);
        if high_contrast {
            let t = ClipboardA11yTokens::for_high_contrast(dark);
            let bg_surface = hex_to_hsla(t.bg_surface, 1.0);
            return Self {
                dark,
                high_contrast: true,
                material,
                translucent_active: false,
                bg_base: hex_to_hsla(t.bg_base, 1.0),
                bg_surface,
                bg_elevated: bg_surface,
                overlay_bg: hex_to_hsla(t.bg_base, 1.0),
                card_bg: hex_to_hsla(t.card_bg, 1.0),
                card_hover_bg: bg_surface,
                card_active_bg: bg_surface,
                card_selected_bg: bg_surface,
                card_active_checked_bg: bg_surface,
                card_active_rim: accent,
                card_checked_rim: accent,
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

        let gp = GpuiPalette::from_tokens_with_material(dark, accent_id, material);
        let accent_soft = hsla(
            gp.accent.h,
            gp.accent.s,
            gp.accent.l,
            if dark { 0.20 } else { 0.12 },
        );
        // 内层卡片底面必须严格不透明合成，避免透出外层主题色同心包边壳把整张卡染成饱和纯蓝！
        let card_solid_base = if dark {
            match material {
                SurfaceMaterial::Warm => hex_to_hsla(0x28231D, 1.0),
                SurfaceMaterial::Acrylic => hex_to_hsla(0x1D2231, 1.0),
                _ => hex_to_hsla(0x1A1D25, 1.0),
            }
        } else {
            match material {
                SurfaceMaterial::Warm => hex_to_hsla(0xFFFDF9, 1.0),
                _ => hex_to_hsla(0xFFFFFF, 1.0),
            }
        };
        let card_active_bg = blend_hsla_opaque(
            card_solid_base,
            gp.accent,
            if dark { 0.14 } else { 0.065 },
        );
        let card_selected_bg = blend_hsla_opaque(
            card_solid_base,
            gp.accent,
            if dark { 0.20 } else { 0.105 },
        );
        let card_active_checked_bg = blend_hsla_opaque(
            card_solid_base,
            gp.accent,
            if dark { 0.26 } else { 0.145 },
        );
        let card_hover_bg = if dark {
            match material {
                SurfaceMaterial::Warm => hex_to_hsla(0x312B23, 1.0),
                _ => hex_to_hsla(0x222633, 1.0),
            }
        } else {
            match material {
                SurfaceMaterial::Warm => hex_to_hsla(0xF7F3EA, 1.0),
                _ => hex_to_hsla(0xF4F6FA, 1.0),
            }
        };

        Self {
            dark,
            high_contrast: false,
            material,
            translucent_active: gp.translucent_active,
            bg_base: gp.window_bg,
            bg_surface: gp.paper_bg,
            bg_elevated: gp.surface_elevated,
            overlay_bg: gp.popover_bg,
            card_bg: card_solid_base,
            card_hover_bg,
            card_active_bg,
            card_selected_bg,
            card_active_checked_bg,
            card_active_rim: gp.accent,
            card_checked_rim: hsla(gp.accent.h, gp.accent.s, gp.accent.l, if dark { 0.72 } else { 0.65 }),
            text_primary: gp.text_primary,
            text_secondary: gp.text_secondary,
            text_muted: gp.text_muted,
            border_outer: gp.border_strong,
            border_subtle: gp.border_subtle,
            border_strong: gp.border_strong,
            accent: gp.accent,
            accent_soft,
            text_on_accent: gp.on_accent,
            danger: gp.danger,
            danger_soft: hsla(gp.danger.h, gp.danger.s, gp.danger.l, if dark { 0.18 } else { 0.12 }),
            success: gp.success,
            warning: gp.warning,
            warning_soft: hsla(gp.warning.h, gp.warning.s, gp.warning.l, if dark { 0.18 } else { 0.14 }),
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
    pub surface_material: SurfaceMaterial,
    pub last_bg_appearance: WindowBackgroundAppearance,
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
    pub viewport: ClipboardViewportCache,
    pub total_count: u64,
    pub matched_count: u64,
    pub pinned_count: u64,
    pub is_loading: bool,
    pub query_seq: u64,

    pub search_query: String,
    pub search_debounce_gen: u64,
    pub filter_kind: String,
    pub queue_state: QueueStateDto,
    pub selection: SelectionState,
    pub multi_select_mode: bool,
    pub merge_sep_index: usize,
    pub trash: TrashCoreState,
    pub density_scope_hint_visible: bool,
    pub clear_history_confirm: bool,
    pub clear_confirm_gen: u64,

    pub list_scroll_y: f64,
    pub list_viewport_h: f32,
    pub list_viewport_w: f32,
    pub list_hover_row: Option<usize>,
    pub scrollbar_hovered: bool,
    pub scrollbar_dragging: bool,
    pub scrollbar_track_top: f32,
    pub scrollbar_grab_in_thumb: f32,
    pub scroll_freeze: ScrollFreezeState,
    pub hover_preview: HoverPreviewState,
    pub pin_order: PinOrderUiState,
    pub dragging_card: bool,
    pub pending_card_drag: Option<PendingCardDrag>,
    pub suppress_next_click_item_id: Option<u64>,
    pub last_mouse_down_double_row: Option<usize>,
    pub last_click_row: Option<(usize, Instant)>,

    pub detail_item: Option<ClipboardItemDto>,
    pub detail_file_entries: Vec<ParsedFileEntry>,
    pub detail_file_probe_gen: u64,
    pub detail_is_editing: bool,

    pub ctx_menu: ContextMenuState,
    pub editing_note_item_id: u64,
    pub toast_text: String,
    pub toast_gen: u64,
    pub tooltip: Option<HoverTooltipState>,

    pub search_input: Entity<InputState>,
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
        let note_ph = locale.tr("notePlaceholder");

        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder(search_ph));
        let note_input = cx.new(|cx| InputState::new(window, cx).placeholder(note_ph));
        let detail_editor = cx.new(|cx| TextareaState::new(window, cx));
        let detail_viewer = cx.new(|cx| TextareaState::new(window, cx));

        let mut subs = Vec::new();
        let clip_win_handle = window.window_handle();
        let weak_self = cx.entity().downgrade();
        // 窗口级全链路按键捕获：保障搜索框获焦态下 Up/Down/PageUp/PageDown/Enter/Shift+Enter/Esc/Ctrl+C/Tab 零丢失，
        // 严格限定窗口句柄避免干扰同进程其他窗口，并实时避让 IME 组字态与划词选区复制。
        subs.push(cx.intercept_keystrokes(move |ev, window, cx| {
            if window.window_handle() != clip_win_handle {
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

        subs.push(cx.subscribe_in(
            &search_input,
            window,
            |this, state, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => {
                    let q = state.read(cx).value().to_string();
                    this.on_search_text_changed(q, cx);
                }
                InputEvent::Focus => {
                    this.request_interactive_focus();
                }
                InputEvent::PressEnter { secondary, shift }
                    if !win32_bridge::is_enter_already_handled()
                        && !this.is_ime_composing_any(cx) =>
                {
                    let eff_shift = *shift || *secondary || win32_bridge::is_shift_key_down();
                    this.dispatch_keyboard_command("Enter", 0, eff_shift, window, cx);
                }
                _ => {}
            },
        ));
        subs.push(cx.subscribe_in(
            &note_input,
            window,
            |this, state, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. })
                    && !this.is_ime_composing_any(cx)
                {
                    let note = state.read(cx).value().to_string();
                    this.submit_editing_note(note, window, cx);
                }
            },
        ));

        let high_contrast = tools3000_win32_shell::runtime_capabilities().high_contrast;
        let sys_ts = tools3000_win32_shell::runtime_capabilities().text_scale_factor;
        let eff_scale = resolve_clipboard_effective_ui_scale(1.0, sys_ts);
        let init_material = current_surface_material();
        let init_bg_app = desired_gpui_background_appearance(init_material);

        let view = Self {
            focus_handle: cx.focus_handle(),
            blobs_dir,
            media_cache,
            local_win32_tx: local_tx,
            image_handles: ClipboardImageHandleCache::new(max_thumbs),
            dark: initial_dark,
            accent_id: normalize_accent_id(&initial_accent).to_string(),
            surface_material: init_material,
            last_bg_appearance: init_bg_app,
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
            viewport: ClipboardViewportCache::default(),
            total_count: 0,
            matched_count: 0,
            pinned_count: 0,
            is_loading: false,
            query_seq: 0,
            search_query: String::new(),
            search_debounce_gen: 0,
            filter_kind: "all".to_string(),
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
            scrollbar_track_top: 0.0,
            scrollbar_grab_in_thumb: 0.0,
            scroll_freeze: ScrollFreezeState::default(),
            hover_preview: HoverPreviewState::default(),
            pin_order: PinOrderUiState::default(),
            dragging_card: false,
            pending_card_drag: None,
            suppress_next_click_item_id: None,
            last_mouse_down_double_row: None,
            last_click_row: None,
            detail_item: None,
            detail_file_entries: Vec::new(),
            detail_file_probe_gen: 0,
            detail_is_editing: false,
            ctx_menu: ContextMenuState::default(),
            editing_note_item_id: 0,
            toast_text: String::new(),
            toast_gen: 0,
            tooltip: None,
            search_input,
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

        // Esc 兜底严格路由回统一分层状态机（先关浮层/清多选/清搜索词，最后才关窗）
        let weak_esc = cx.entity().downgrade();
        let win_h_esc = window.window_handle();
        let app_esc = cx.to_async();
        win32_bridge::set_escape_fallback_sink(Some(Rc::new(move || {
            let weak = weak_esc.clone();
            let mut async_cx = app_esc.clone();
            let _ = async_cx.update_window(win_h_esc, |_, window, cx| {
                let _ = weak.update(cx, |v, cx| {
                    v.dispatch_keyboard_command("Escape", 0, false, window, cx);
                });
            });
        })));

        let weak_drag = cx.entity().downgrade();
        let win_h_drag = window.window_handle();
        let app_drag = cx.to_async();
        win32_bridge::set_native_drag_sink(Some(Rc::new(
            move |hwnd, item_ids, _async_trustworthy| {
                if item_ids.is_empty() {
                    return;
                }
                struct NativeDragBatchContext {
                    found_pairs: Vec<(u64, Option<ClipboardItemDto>)>,
                    blobs_dir: PathBuf,
                    separator: String,
                    keep_open: bool,
                }
                let batch_ctx: Option<NativeDragBatchContext> = {
                    let mut acx = app_drag.clone();
                    acx.update_window(win_h_drag, |_, _, cx| {
                        weak_drag.upgrade().map(|ent| {
                            let v = ent.read(cx);
                            let keep_open = v.pinned || v.settings.keep_open_after_drag;
                            let separator = MERGE_SEPARATORS
                                [v.merge_sep_index % MERGE_SEPARATORS.len()]
                            .to_string();
                            let found_pairs: Vec<(u64, Option<ClipboardItemDto>)> = item_ids
                                .iter()
                                .map(|&id| (id, v.find_item_by_id(id).cloned()))
                                .collect();
                            NativeDragBatchContext {
                                found_pairs,
                                blobs_dir: v.blobs_dir.clone(),
                                separator,
                                keep_open,
                            }
                        })
                    })
                    .ok()
                    .flatten()
                };
                let Some(NativeDragBatchContext {
                    found_pairs,
                    blobs_dir,
                    separator,
                    keep_open,
                }) = batch_ctx
                else {
                    return;
                };

                // 严格按勾选顺序解析全部条目；对于跨页未加载条目、超长文本(>16KiB)或缺失 htmlFile 条目，
                // 走短超时本地快查补全（单次最多同步拉取 24 条防大选区阻塞，其余由 P1 SQLite 完整补齐）。
                let mut resolved_items: Vec<ClipboardItemDto> =
                    Vec::with_capacity(found_pairs.len());
                let mut fetched_full_list: Vec<(u64, ClipboardItemDto)> = Vec::new();
                let mut sync_fetch_budget: usize = 24;
                for (id, cached_opt) in found_pairs {
                    let needs_fetch = match &cached_opt {
                        None => true,
                        Some(it) => {
                            it.kind != "image"
                                && (it.text.is_none()
                                    || (it.has_rich_text && it.html_file.is_empty()))
                        }
                    };
                    if needs_fetch && sync_fetch_budget > 0 {
                        sync_fetch_budget -= 1;
                        if let Some(full) = role_host::fetch_clipboard_drag_item_sync(id, 100) {
                            fetched_full_list.push((id, full.clone()));
                            resolved_items.push(full);
                            continue;
                        }
                    }
                    if let Some(it) = cached_opt {
                        resolved_items.push(it);
                    }
                }
                if resolved_items.is_empty() {
                    return;
                }
                let effective_ids: Vec<u64> = resolved_items.iter().map(|it| it.id).collect();
                let primary_id = effective_ids[0];

                record_native_drag_trigger();
                emit_clipboard_action(
                    "nativeDragStarted",
                    json!({ "id": primary_id, "ids": effective_ids }),
                );
                // 方案 A：GPUI 同线程原生 COM OLE DoDragDrop + 跨 UIPI 安全模态拖放环 + 4 重安全过滤
                let outcome = run_same_thread_ole_drag_items(
                    &resolved_items,
                    &separator,
                    &blobs_dir,
                    hwnd,
                );
                // 关键时序防竞态：若拖后需隐藏面板，必须在派发 nativeDragFinished 给 P1 第二引擎前先同步隐藏本窗
                let hid_locally = outcome.delivered() && !keep_open;
                if hid_locally {
                    let _guard = win32_bridge::ScopedLocalHideGuard::enter();
                    win32_bridge::force_hide_hwnd(hwnd, false);
                }
                let mut finished_payload = build_native_drag_finished_payload_for_items(
                    &effective_ids,
                    &separator,
                    &outcome,
                );
                if let Some(obj) = finished_payload.as_object_mut() {
                    obj.insert("sourceHwnd".to_string(), json!(hwnd.0 as isize));
                    obj.insert("hidLocally".to_string(), json!(hid_locally));
                }
                emit_clipboard_action("nativeDragFinished", finished_payload);
                let mut acx = app_drag.clone();
                let delivered_batch = outcome.delivered() && effective_ids.len() > 1;
                let _ = acx.update_window(win_h_drag, |_, _, cx| {
                    let _ = weak_drag.update(cx, |v, cx| {
                        for (fid, full) in fetched_full_list.drain(..) {
                            if let Some(cached) = v.viewport.find_by_id_mut(fid) {
                                if full.text.is_some() {
                                    cached.text = full.text;
                                }
                                if !full.html_file.is_empty() {
                                    cached.html_file = full.html_file;
                                }
                                if !full.rtf_file.is_empty() {
                                    cached.rtf_file = full.rtf_file;
                                }
                            }
                        }
                        if delivered_batch {
                            v.selection.selected_ids.clear();
                            v.multi_select_mode = false;
                        }
                        if hid_locally {
                            v.visible = false;
                            v.window_focused = false;
                        }
                        v.on_drag_ended(cx);
                    });
                });
            },
        )));

        let weak_pin = cx.entity().downgrade();
        let win_h_pin = window.window_handle();
        let app_pin = cx.to_async();
        win32_bridge::set_pin_drag_sink(Some(Rc::new(
            move |hwnd, item_id, trigger_raw, _async_trustworthy| {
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
        ClipPalette::build_for_material(
            self.dark,
            &self.accent_id,
            self.surface_material,
            self.high_contrast,
        )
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

    /// 精确动态计算列表区上方的全部顶栏/筛选/引导/回收站/队列/批量栏高度（白名单 #4 已移除分组栏）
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
        self.detail_is_editing || self.editing_note_item_id != 0
    }

    pub fn is_ime_composing_any(&self, cx: &Context<Self>) -> bool {
        self.ime_composing
            || self.search_input.read(cx).is_composing()
            || self.note_input.read(cx).is_composing()
            || self.detail_editor.read(cx).is_composing()
    }

    pub fn overlay_blocks_hover_preview(&self) -> bool {
        is_hover_preview_blocked_by_overlay(
            self.ctx_menu.open,
            0,
            self.editing_note_item_id != 0,
        )
    }

    #[inline]
    pub fn total_rows(&self) -> usize {
        self.viewport.total_rows()
    }

    #[inline]
    pub fn item_at(&self, row: usize) -> Option<&ClipboardItemDto> {
        self.viewport.get(row)
    }

    /// 检查当前可视窗口及相邻预取页是否缺失数据，缺失则向 P1 发送 `queryPage` / `queryTrash`。
    pub fn ensure_viewport_pages_loaded(&mut self) {
        let total = self.total_rows();
        if total == 0 {
            return;
        }
        let rh = self.row_height_px() as f64;
        let vwin = compute_virtual_scroll_window_f64(
            self.list_scroll_y,
            self.list_viewport_h as f64,
            rh,
            total,
            VIRTUAL_POOL_OVERSCAN_ROWS,
        );
        let reqs = self.viewport.plan_missing_page_requests(
            vwin.overscan_start,
            vwin.overscan_end,
            Instant::now(),
        );
        if reqs.is_empty() {
            return;
        }
        let exclude_pinned =
            self.filter_kind != "pinned" && self.settings.hide_pinned_in_other_categories;
        for (offset, limit) in reqs {
            if self.trash.trash_mode {
                emit_clipboard_action(
                    "queryTrash",
                    json!({
                        "query": self.search_query,
                        "offset": offset,
                        "limit": limit,
                        "requestSeq": self.query_seq,
                    }),
                );
            } else {
                emit_clipboard_action(
                    "queryPage",
                    json!({
                        "query": self.search_query,
                        "kind": self.filter_kind,
                        "groupId": "",
                        "excludePinned": exclude_pinned,
                        "offset": offset,
                        "limit": limit,
                        "requestSeq": self.query_seq,
                    }),
                );
            }
        }
    }

    pub fn find_item_by_id(&self, id: u64) -> Option<&ClipboardItemDto> {
        if let Some(d) = self.detail_item.as_ref().filter(|d| d.id == id) {
            return Some(d);
        }
        self.viewport.find_by_id(id)
    }

    pub fn active_item(&self) -> Option<&ClipboardItemDto> {
        let idx = resolve_clamped_active_index(self.selection.active_index, self.total_rows())?;
        self.item_at(idx)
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

/// 纯函数：融合 GPUI `window.bounds()` 与 Win32 真实客户区物理像素换算结果，
/// 作为历史剪贴板视口第二道绝对防线（杜绝任何 DPI/重入滞后导致右侧按钮与底栏溢出裁切）。
pub(crate) fn resolve_effective_clipboard_viewport_size(
    bounds_w: f32,
    bounds_h: f32,
    win32_client_logical: Option<(f32, f32)>,
) -> (f32, f32) {
    let (raw_w, raw_h) = match win32_client_logical {
        Some((cw, ch)) if cw.is_finite() && ch.is_finite() && cw >= 240.0 && ch >= 200.0 => {
            (cw, ch)
        }
        _ => (bounds_w, bounds_h),
    };
    (raw_w.max(380.0), raw_h.max(360.0))
}

/// 纯函数：计算右侧只读文本详情划词框的客户区逻辑矩形 `(left, top, right, bottom)`，
/// 精准避开详情页顶栏备注芯片与底部操作按钮栏，供 P2 `WM_MOUSEACTIVATE` 与 P1 `WH_MOUSE_LL` 双端首击获焦。
#[allow(clippy::too_many_arguments)]
pub(crate) fn compute_detail_viewer_rect_logical(
    window_width: f32,
    window_height: f32,
    split_ratio: f32,
    show_preview: bool,
    is_text_readonly: bool,
    top_chrome: f32,
    footer_h: f32,
    effective_ui_scale: f32,
    is_rtl: bool,
) -> (f32, f32, f32, f32) {
    if !show_preview || !is_text_readonly {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let scale = effective_ui_scale.max(1.0);
    let split_w = (window_width * split_ratio.clamp(0.34, 0.72)).round();
    let pad_x = (12.0 * scale).round();
    let (l, r) = if is_rtl {
        (pad_x, (window_width - split_w - 5.0 - pad_x).max(pad_x))
    } else {
        (split_w + 5.0 + pad_x, (window_width - pad_x).max(split_w + 5.0 + pad_x))
    };
    // 避开详情页顶部应用头 + 备注芯片 + 字符数/编辑行，以及底部 5 枚动作按钮栏
    let t = top_chrome + (84.0 * scale).round();
    let b = window_height - footer_h - (52.0 * scale).round();
    if r - l < 80.0 || b - t < 60.0 {
        return (0.0, 0.0, 0.0, 0.0);
    }
    (l.max(0.0), t.max(0.0), r.min(window_width), b.min(window_height))
}

impl Render for ClipboardAppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let wb = window.bounds();
        let scale = window.scale_factor().max(1.0);
        let active_hwnd = win32_bridge::active_hwnd();
        let raw_client = win32_bridge::client_logical_size(active_hwnd, scale);
        let (w, h) = resolve_effective_clipboard_viewport_size(
            f32::from(wb.size.width),
            f32::from(wb.size.height),
            raw_client,
        );
        self.window_width = w;
        self.window_height = h;
        self.sync_win32_resize_policy();

        // 第二道防线：若 GPUI 内部 viewport_size 与真实 Win32 客户区出现 >2px 漂移，
        // 幂等异步补发 WM_SIZE 脱离 AppCell 自愈 SwapChain 与视口尺寸
        let vp = window.viewport_size();
        if (f32::from(vp.width) - w).abs() > 2.0 || (f32::from(vp.height) - h).abs() > 2.0 {
            let _ = win32_bridge::post_async_wm_size_resync_if_needed(active_hwnd);
        }

        // 实时同步顶栏搜索框 + 右侧只读文本区客户区物理矩形与模态打字态给 WM_MOUSEACTIVATE 及 P1 WH_MOUSE_LL
        let win32_dpi_scale = (win32_bridge::query_window_dpi(active_hwnd) as f32 / 96.0).max(scale);
        let narrow_mode = w <= 540.0;
        let has_clearable = !self.trash.trash_mode && self.total_count > self.pinned_count;
        let show_minimal_trash = self.settings.minimal_mode
            && (self.trash.retention_days > 0
                || self.trash.trash_count > 0
                || self.trash.trash_mode);
        let top_plan = header_bars::resolve_top_bar_layout_plan(
            w,
            self.effective_ui_scale,
            !narrow_mode,
            self.clear_history_confirm,
            has_clearable,
            show_minimal_trash,
            self.trash.trash_count,
            self.size_locked,
        );
        let (sl, st, sr, sb) = header_bars::compute_top_bar_search_rect_logical(
            w,
            self.effective_ui_scale,
            &top_plan,
            self.is_rtl(),
        );
        let show_preview_for_zones = self.show_preview_pane_effective();
        let top_chrome_for_zones = self.compute_top_chrome_height_px();
        let footer_h_for_zones = self.compute_footer_height_px();
        let is_text_readonly_detail = !self.detail_is_editing
            && !self.trash.trash_mode
            && self
                .detail_item
                .as_ref()
                .is_some_and(|i| i.kind == "text");
        let (dl, dt, dr, db) = compute_detail_viewer_rect_logical(
            w,
            h,
            self.split_ratio,
            show_preview_for_zones,
            is_text_readonly_detail,
            top_chrome_for_zones,
            footer_h_for_zones,
            self.effective_ui_scale,
            self.is_rtl(),
        );
        let search_phys = (
            (sl * win32_dpi_scale).round() as i32,
            (st * win32_dpi_scale).round() as i32,
            (sr * win32_dpi_scale).round() as i32,
            (sb * win32_dpi_scale).round() as i32,
        );
        let detail_phys = (
            (dl * win32_dpi_scale).round() as i32,
            (dt * win32_dpi_scale).round() as i32,
            (dr * win32_dpi_scale).round() as i32,
            (db * win32_dpi_scale).round() as i32,
        );
        let modal_typing = self.is_typing_in_editor();
        if win32_bridge::update_typing_hit_zones_with_detail(
            search_phys,
            detail_phys,
            modal_typing,
        ) && self.visible
        {
            emit_clipboard_action(
                "typingZonesChanged",
                json!({
                    "searchRect": [search_phys.0, search_phys.1, search_phys.2, search_phys.3],
                    "detailRect": [detail_phys.0, detail_phys.1, detail_phys.2, detail_phys.3],
                    "modalTyping": modal_typing,
                }),
            );
        }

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
        let split_layout = resolve_split_pane_layout(
            w,
            self.effective_ui_scale,
            self.split_ratio.clamp(0.34, 0.72),
            self.show_preview_pane_effective(),
            220.0,
            220.0,
            5.0,
        );
        let show_preview = split_layout.show_secondary;
        let split_w = split_layout.primary_width;
        let _container_metrics = ContainerMetrics::from_logical(w, self.effective_ui_scale);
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
            .w(px(w))
            .h(px(h))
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
                    let track_h = (this.list_viewport_h - 4.0).max(1.0) as f64;
                    let total_h =
                        ((this.total_rows() as f64) * (this.row_height_px() as f64)).max(track_h);
                    let thumb_h =
                        (((this.list_viewport_h as f64) / total_h) * track_h).clamp(36.0, track_h);
                    let max_thumb_travel = (track_h - thumb_h).max(1.0);
                    let max_scroll = this.max_list_scroll_y();
                    if max_scroll > 0.0 {
                        let thumb_top =
                            ((my - this.scrollbar_track_top - this.scrollbar_grab_in_thumb) as f64)
                                .clamp(0.0, max_thumb_travel);
                        let ratio = (thumb_top / max_thumb_travel).clamp(0.0, 1.0);
                        this.list_scroll_y = ratio * max_scroll;
                        this.ensure_viewport_pages_loaded();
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
                if let Some(ref pending) = this.pending_card_drag {
                    let expected_btn = if pending
                        .trigger
                        .is_some_and(PinDragTrigger::uses_middle_button)
                    {
                        MouseButton::Middle
                    } else {
                        MouseButton::Left
                    };
                    if ev.pressed_button == Some(expected_btn) {
                        this.try_start_card_drag_on_move(mx, my, cx);
                    } else {
                        this.pending_card_drag = None;
                    }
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
    fn clip_palette_responds_to_all_five_surface_materials() {
        let solid_l = ClipPalette::build_for_material(false, "blue", SurfaceMaterial::Solid, false);
        let warm_l = ClipPalette::build_for_material(false, "blue", SurfaceMaterial::Warm, false);
        let mica_l = ClipPalette::build_for_material(false, "blue", SurfaceMaterial::Mica, false);
        let acrylic_d =
            ClipPalette::build_for_material(true, "violet", SurfaceMaterial::Acrylic, false);

        assert_eq!(solid_l.material, SurfaceMaterial::Solid);
        assert_eq!(warm_l.material, SurfaceMaterial::Warm);
        assert_eq!(mica_l.material, SurfaceMaterial::Mica);
        assert_eq!(acrylic_d.material, SurfaceMaterial::Acrylic);
        // 护眼暖纸与纯净瓷纸色板必须存在可感知温差
        assert_ne!(solid_l.bg_base, warm_l.bg_base);
        assert_ne!(solid_l.card_bg, warm_l.card_bg);
        // 内层选中/勾选卡面必须严格不透明（防透穿外层主题色同心包边壳把整卡染蓝压字）
        for p in [solid_l, warm_l, mica_l, acrylic_d] {
            assert!(p.card_bg.a >= 0.99);
            assert!(p.card_active_bg.a >= 0.99);
            assert!(p.card_selected_bg.a >= 0.99);
            assert!(p.card_active_checked_bg.a >= 0.99);
        }
        // 高对比度始终回退 WCAG AAA 实底
        let hc_warm = ClipPalette::build_for_material(true, "blue", SurfaceMaterial::Warm, true);
        assert!(hc_warm.high_contrast);
        assert!(!hc_warm.translucent_active);
        assert_eq!(hc_warm.bg_base, hex_to_hsla(0x000000, 1.0));
    }

    #[test]
    fn clipboard_whitelist4_zero_group_ui_entries_and_i18n_keys_valid() {
        let header_src = include_str!("header_bars.rs");
        let secondary_src = include_str!("header_bars_secondary.rs");
        let detail_src = include_str!("detail_pane.rs");
        let overlays_src = include_str!("overlays.rs");
        let list_src = include_str!("list_pane.rs");

        // 白名单 #4 永久守卫：历史剪贴板前端零分组入口、零「未分组」标签、零分组选择弹窗
        assert!(!header_src.contains("clip-filter-new-group"));
        assert!(!header_src.contains("render_group_bar_opt"));
        assert!(!secondary_src.contains("clip-batch-group"));
        assert!(!detail_src.contains("clip-detail-group-pill"));
        assert!(!overlays_src.contains("ctx-group"));
        assert!(!overlays_src.contains("render_group_picker_modal"));
        assert!(!list_src.contains("group_name"));

        // 5 处曾拼错的 i18n key 绝不可复燃，且所有常用 key 在中英文词典中均为非空真实译文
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
        assert!(list_src.contains("view.compute_top_chrome_height_px() as f64"));
        assert!(list_src.contains("(row as f64) * (rh as f64)"));

        let actions_src = include_str!("actions.rs");
        assert!(actions_src.contains("is_detail_viewer_focused"));

        let header_src = include_str!("header_bars.rs");
        assert!(header_src.contains("clip-filter-pills-scroll"));
    }

    #[test]
    fn clipboard_interaction_ergonomics_regressions_are_guarded() {
        let actions_src = include_str!("actions.rs");
        let ipc_src = include_str!("ipc_handlers.rs");
        let win32_src = include_str!("win32_bridge.rs");
        let list_src = include_str!("list_pane.rs");
        let overlays_src = include_str!("overlays.rs");

        // 1. Esc 分层必须先清非空搜索词，再按 Esc 才关窗
        assert!(actions_src.contains("else if !self.search_query.is_empty()"));
        assert!(actions_src.contains("self.clear_search_query(window, cx)"));
        // 2. auto_focus_search == false 且允许获焦时必须显式聚焦根 focus_handle
        assert!(ipc_src.contains("window.focus(&self.focus_handle, cx)"));
        // 3. 窗口级按键捕获支持搜索态 Up/Down/PageUp/PageDown/Enter/Shift+Enter/Ctrl+C/Tab/Home/End/Space
        assert!(actions_src.contains("fn handle_intercepted_keystroke("));
        assert!(actions_src.contains("\"CopySelected\""));
        assert!(actions_src.contains("openImageViewer"));
        // 4. 拖拽阈值对齐 main (7px -> 49.0) 且拖放后防误触单击
        assert!(actions_src.contains("dx * dx + dy * dy < 49.0"));
        assert!(actions_src.contains("suppress_next_click_item_id"));
        // 5. Win32 子类监听 WM_MOUSELEAVE 离窗 0ms 关悬停预览
        assert!(win32_src.contains("WM_MOUSELEAVE"));
        assert!(win32_src.contains("LocalWin32Event::MouseLeave"));
        // 6. 卡片常规态常驻 1..9 角标且行内按钮带 Tooltip + 同心圆角包边
        assert!(list_src.contains("pal.card_active_rim"));
        assert!(list_src.contains("Tooltip::new(tip_copy.clone())"));
        // 7. 右键菜单支持单次右键跨行瞬切与滚轮透传收起
        assert!(overlays_src.contains("hit_test_list_row_at_window_pos"));
        assert!(overlays_src.contains("this.on_list_scroll_delta(dy, cx)"));
        // 8. P0-1 防回归：严禁在持有 AppCell 期间同步 SetWindowPos；根容器按真实客户区宽高锁定
        let role_src = include_str!("role_host.rs");
        assert!(role_src.contains("execute_clipboard_show_plan_outside_app_cell"));
        assert!(win32_src.contains("ShowWindowAsync(hwnd, if maximized"));
        assert!(!ipc_src.contains("win32_bridge::apply_window_rect_two_stage("));
        // 9. P0-2 防回归：WM_MOUSEACTIVATE 放行搜索框/编辑态真激活 + 3 级前景破锁与 SetFocus
        let header_src = include_str!("header_bars.rs");
        assert!(win32_src.contains("should_activate_on_mouse_activate"));
        assert!(win32_src.contains("promote_clipboard_foreground_and_keyboard_focus"));
        assert!(header_src.contains("focus_search_input_on_pointer_down"));
        // 10. 原生 Win32 非客户区 8 向缩放 + 通用层无焦指针直拖 + 256 桶分片拖放防回归：
        // 严禁复燃前端假热区 div，严禁在 native_drag.rs 退化回扁平 blobs_dir.join(...)，右侧详情预览图必须可起拖
        assert!(!overlays_src.contains("clip-rz-"));
        assert!(win32_src.contains("WM_NCHITTEST"));
        assert!(win32_src.contains("WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK"));
        assert!(win32_src.contains("hit_test_8way_with_top_edge"));
        assert!(win32_src.contains("NoActivateDragSession"));
        assert!(win32_src.contains("strip_no_activate_style_in_place"));
        assert!(win32_src.contains("emit_host(\"sizeMoveEnd\""));
        let native_drag_src = include_str!("native_drag.rs");
        assert!(native_drag_src.contains("resolve_media_blob_path"));
        assert!(!native_drag_src.contains("blobs_dir.join("));
        let detail_src = include_str!("detail_pane.rs");
        assert!(detail_src.contains("this.pending_card_drag = Some(PendingCardDrag"));
        assert!(include_str!("mod.rs").contains("resolve_split_pane_layout"));
        // 11. 跨 UIPI High-IL 拖窗/修饰键透传与保序混合批量拖放防回归守卫
        assert!(win32_src.contains("WM_CLIP_EXTERNAL_POINTER_UP"));
        assert!(win32_src.contains("WM_CLIP_EXTERNAL_POINTER_MODS"));
        assert!(win32_src.contains("update_from_mouse_move"));
        assert!(win32_src.contains("request_begin_native_drag_items"));
        assert!(native_drag_src.contains("build_drag_payload_for_items"));
        assert!(native_drag_src.contains("run_uipi_safe_drag_modal"));
        assert!(include_str!("list_pane.rs").contains("last_pointer_had_ctrl"));
        assert!(include_str!("actions.rs").contains("resolve_ordered_drag_item_ids"));
    }

    #[test]
    fn viewport_resync_and_search_hit_zone_cover_150dpi_target() {
        // 150% DPI 1140x840 物理窗 -> 逻辑 760x560，即便 bounds 滞后也必须精确收敛到 760x560
        let (w, h) = resolve_effective_clipboard_viewport_size(1140.0, 840.0, Some((760.0, 560.0)));
        assert_eq!((w, h), (760.0, 560.0));

        // 150% DPI E2E 点击顶栏搜索框靶心 (cw*0.40 = 456px, 28*1.5 = 42px) 必须 100% 落入搜索热区
        let plan = header_bars::resolve_top_bar_layout_plan(760.0, 1.0, true, false, true, false, 0, false);
        let (sl, st, sr, sb) = header_bars::compute_top_bar_search_rect_logical(760.0, 1.0, &plan, false);
        let scale = 1.5_f32;
        let phys_rect = (
            (sl * scale).round() as i32,
            (st * scale).round() as i32,
            (sr * scale).round() as i32,
            (sb * scale).round() as i32,
        );
        assert!(win32_bridge::should_activate_on_mouse_activate(
            true,
            false,
            456,
            42,
            phys_rect,
            windows::Win32::UI::WindowsAndMessaging::WM_LBUTTONDOWN,
        ));
        // 顶栏右侧置顶按钮 (x=1008, y=42) 与列表卡片 (x=210, y=192) 必须维持无焦悬浮态
        assert!(!win32_bridge::should_activate_on_mouse_activate(
            true,
            false,
            1008,
            42,
            phys_rect,
            windows::Win32::UI::WindowsAndMessaging::WM_LBUTTONDOWN,
        ));
        assert!(!win32_bridge::should_activate_on_mouse_activate(
            true,
            false,
            210,
            192,
            phys_rect,
            windows::Win32::UI::WindowsAndMessaging::WM_LBUTTONDOWN,
        ));

        // 150% DPI 右侧只读正文预览区 (Step 4b: x=cw*0.72=821, y=180*1.5=270) 必须命中，底部操作栏 (y=770) 保持无焦
        let (dl, dt, dr, db) = compute_detail_viewer_rect_logical(
            760.0, 560.0, 0.56, true, true, 86.0, 34.0, 1.0, false,
        );
        let detail_phys = (
            (dl * scale).round() as i32,
            (dt * scale).round() as i32,
            (dr * scale).round() as i32,
            (db * scale).round() as i32,
        );
        assert!(win32_bridge::should_activate_on_mouse_activate_with_zones(
            true,
            false,
            821,
            270,
            phys_rect,
            detail_phys,
            windows::Win32::UI::WindowsAndMessaging::WM_LBUTTONDOWN,
        ));
        assert!(!win32_bridge::should_activate_on_mouse_activate_with_zones(
            true,
            false,
            821,
            770,
            phys_rect,
            detail_phys,
            windows::Win32::UI::WindowsAndMessaging::WM_LBUTTONDOWN,
        ));
    }
}
