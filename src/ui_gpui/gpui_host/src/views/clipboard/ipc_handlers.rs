// ─────────────────────────────────────────────────────────────────────────────
// views/clipboard/ipc_handlers.rs — 下行 IPC 命令处理、媒体解码消费、缓存修剪与诊断
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::HashMap;
use std::path::PathBuf;

use gpui_kit::{Context, Focusable as _, Window};
use serde_json::{json, Value};
use t3k_clipboard_ui_core::a11y_theme::{clamp_ui_scale, resolve_clipboard_effective_ui_scale};
use t3k_clipboard_ui_core::domain::parse_file_entries;
use t3k_clipboard_ui_core::hover_preview::hover_preview_allowed_for_effective_pane;
use t3k_clipboard_ui_core::i18n::LocaleBundle;
use t3k_clipboard_ui_core::media::{DecodedMediaResult, ImageCacheKey};
use t3k_clipboard_ui_core::protocol::{
    normalize_list_density, sanitize_density_by_category, AppMetaDto, AppearancePayload,
    ClipboardItemDto, DiagnosticsSnapshot, GroupsSnapshotDto, QuerySnapshotDto, QueueStateDto,
    SettingsPayload, ShowPayload, TrashSnapshotDto, WindowStatePayload,
};
use t3k_clipboard_ui_core::scroll_pool::{compute_prefetch_window, THUMB_PREFETCH_RADIUS_ROWS};
use t3k_clipboard_ui_core::selection::SelectionState;
use t3k_clipboard_ui_core::state_helpers::plan_items_snapshot_update;
use t3k_clipboard_ui_core::win32_policy::resolve_clipboard_min_width_dip;
use tools3000_win32_shell::DwmBackdropMode;

use crate::theme_bridge::{
    apply_gpui_theme, current_surface_material, desired_gpui_background_appearance,
    normalize_accent_id, set_current_surface_material, should_sync_gpui_background_appearance,
    SurfaceMaterial,
};

use super::role_host::emit_clipboard_action;
use super::{win32_bridge, ClipboardAppView};

/// 脱离 `AppCell` / `Window` 借用栈后执行的 Win32 落位与显窗计划：
/// 彻底根治在 `handle.update(cx, ...)` 期间同步调用 `SetWindowPos` 引发 `WM_SIZE` 重入失败、
/// 导致 `gpui::Window::viewport_size` 卡死在 `CW_USEDEFAULT` 而裁切 150% DPI 右侧与底栏的缺陷。
#[derive(Debug, Clone, Copy)]
pub struct PreparedClipboardShowPlan {
    pub hwnd_raw: isize,
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub maximized: bool,
    pub preserve_focus: bool,
    pub auto_focus_search: bool,
    pub topmost: bool,
    pub dark: bool,
    pub dwm_mode: DwmBackdropMode,
    pub show_epoch: u64,
}

impl ClipboardAppView {
    /// 仅同步 GPUI 视图背景材质状态（不触发 Win32 几何消息，可在 `handle.update` 内安全调用）
    pub fn sync_gpui_background_appearance_only(&mut self, window: &mut Window) {
        let target_bg = desired_gpui_background_appearance(self.surface_material);
        if should_sync_gpui_background_appearance(self.last_bg_appearance, target_bg) {
            window.set_background_appearance(target_bg);
            self.last_bg_appearance = target_bg;
        }
    }

    /// 同步剪贴板窗口的 5 档表面材质与 Win11 DWM / Win10 RGN 圆角属性（跨实底/半透边界才切 GPUI 背景态，0 闪烁）
    pub fn sync_window_material_chrome(&mut self, window: &mut Window) {
        self.sync_gpui_background_appearance_only(window);
        let hwnd = win32_bridge::active_hwnd();
        win32_bridge::apply_popup_chrome_with_material(
            hwnd,
            self.dark,
            12,
            self.maximized,
            self.surface_material.dwm_mode(),
        );
    }

    /// 同步 Win32 原生 8 向非客户区缩放许可与分栏动态最小宽度（单栏 380 / 双栏 560 DIP）
    pub fn sync_win32_resize_policy(&self) {
        let resizable = !self.maximized && !self.size_locked && !self.bounds_locked;
        let min_w = resolve_clipboard_min_width_dip(
            self.settings.show_preview_pane,
            self.settings.minimal_mode,
        );
        win32_bridge::set_resize_policy(resizable, min_w);
    }

    /// 阶段 1（持有 `AppCell` 期间）：纯 Rust 状态准备并产出脱锁 Win32 落位计划（0 `SetWindowPos` / 0 `ShowWindow`）
    pub fn prepare_show_payload_state(
        &mut self,
        payload: ShowPayload,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> PreparedClipboardShowPlan {
        self.visible = true;
        self.dpi = payload.dpi.max(96);
        self.pinned = payload.pinned;
        self.maximized = payload.maximized;
        self.fixed_locked = payload.fixed_locked;
        self.bounds_locked = payload.lock_bounds;
        self.size_locked = payload.size_locked;
        self.sync_win32_resize_policy();
        self.surface_material = current_surface_material();
        if payload.split_ratio.is_finite() && (0.30..=0.75).contains(&payload.split_ratio) {
            self.split_ratio = payload.split_ratio;
        }
        if let Some(u) = payload.ui_scale {
            self.user_ui_scale = clamp_ui_scale(u);
            self.recompute_effective_ui_scale();
        }
        self.show_epoch = payload.show_epoch;
        win32_bridge::set_show_epoch(payload.show_epoch);
        self.reset_ephemeral_ui_state();
        // 呼出时对齐 main：默认回到列表顶部并确保激活项可见
        self.list_scroll_y = 0.0;
        if let Some(idx) =
            t3k_clipboard_ui_core::state_helpers::resolve_clamped_active_index(
                self.selection.active_index,
                self.total_rows(),
            )
        {
            self.selection.active_index = idx;
            self.ensure_row_visible(idx);
        }
        self.sync_gpui_background_appearance_only(window);

        let (left, top, right, bottom) =
            if payload.rect.width() >= 300 && payload.rect.height() >= 240 {
                (
                    payload.rect.left,
                    payload.rect.top,
                    payload.rect.right,
                    payload.rect.bottom,
                )
            } else {
                let scale = (self.dpi.max(96) as f32) / 96.0;
                let w = (760.0 * scale).round() as i32;
                let h = (560.0 * scale).round() as i32;
                let (l, t) = win32_bridge::compute_fallback_centered_origin(w, h);
                (l, t, l + w, t + h)
            };

        self.prefetch_visible_thumbs();
        self.sync_active_preview_and_media(cx);
        cx.notify();

        PreparedClipboardShowPlan {
            hwnd_raw: win32_bridge::active_hwnd_raw(),
            left,
            top,
            right,
            bottom,
            maximized: self.maximized,
            preserve_focus: payload.preserve_focus,
            auto_focus_search: payload.auto_focus_search,
            // 对齐 main:clipboard.slint `always-on-top: true`：可见悬浮期始终保持 HWND_TOPMOST
            topmost: true,
            dark: self.dark,
            dwm_mode: self.surface_material.dwm_mode(),
            show_epoch: payload.show_epoch,
        }
    }

    /// 阶段 3（脱锁 Win32 落位与显现完成后）：同步焦点、发射 `showAck` 并强制刷新视口首帧
    pub fn finalize_after_show(
        &mut self,
        show_epoch: u64,
        preserve_focus: bool,
        auto_focus_search: bool,
        fg_activated: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !preserve_focus {
            if fg_activated {
                self.window_focused = true;
            }
            if auto_focus_search {
                self.focus_search_input(window, cx);
            } else {
                // 关键修复：auto_focus_search == false 且允许获焦时必须显式聚焦根 focus_handle，
                // 确保首帧方向键 / Enter / Shift+Enter / Space / Delete / Ctrl+C / Esc 100% 直通！
                window.focus(&self.focus_handle, cx);
            }
        }
        emit_clipboard_action(
            "showAck",
            json!({
                "showEpoch": show_epoch,
                "preserveFocus": preserve_focus,
            }),
        );
        self.prefetch_visible_thumbs();
        self.sync_active_preview_and_media(cx);
        window.refresh();
        cx.notify();
    }

    pub fn apply_hide(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        self.window_focused = false;
        self.cancel_hover_preview_now();
        self.reset_ephemeral_ui_state();
        let hwnd = win32_bridge::active_hwnd();
        let _guard = win32_bridge::ScopedLocalHideGuard::enter();
        win32_bridge::force_hide_hwnd(hwnd, false);
        cx.notify();
    }

    pub fn apply_appearance(
        &mut self,
        payload: AppearancePayload,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dark = payload.dark;
        if !payload.accent_color.trim().is_empty() {
            self.accent_id = normalize_accent_id(&payload.accent_color).to_string();
        }
        if !payload.surface_material.trim().is_empty() {
            let mat = SurfaceMaterial::from_id(&payload.surface_material);
            set_current_surface_material(mat);
            self.surface_material = mat;
        } else {
            self.surface_material = current_surface_material();
        }
        if let Some(u) = payload.ui_scale {
            self.user_ui_scale = clamp_ui_scale(u);
        }
        self.high_contrast = tools3000_win32_shell::runtime_capabilities().high_contrast;
        self.recompute_effective_ui_scale();

        let raw_tag = payload.language_tag.trim();
        let tag = if raw_tag.is_empty() || raw_tag.eq_ignore_ascii_case("auto") {
            let resolved = crate::i18n::locale_code();
            if !resolved.trim().is_empty() && !resolved.eq_ignore_ascii_case("auto") {
                resolved
            } else {
                self.last_synced_lang_tag.clone()
            }
        } else {
            raw_tag.to_string()
        };
        let is_rtl = payload.is_rtl.or_else(|| tag.eq_ignore_ascii_case("ar").then_some(true));
        let _ = crate::i18n::set_locale_state(&tag, Some(&tag), is_rtl, None, None);
        self.locale = LocaleBundle::new(&tag, is_rtl, payload.custom_overrides);
        self.sync_cached_input_placeholders(&tag, window, cx);

        apply_gpui_theme(self.dark, &self.accent_id, Some(window), cx);
        self.sync_window_material_chrome(window);
        cx.notify();
    }

    pub fn apply_settings(
        &mut self,
        mut s: SettingsPayload,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        s.list_density = normalize_list_density(&s.list_density).to_string();
        s.list_density_by_category = sanitize_density_by_category(&s.list_density_by_category);
        if self.trash.sync_retention_days(s.trash_retention_days) {
            emit_clipboard_action("exitTrashMode", json!({}));
        }
        self.settings = s;
        if !hover_preview_allowed_for_effective_pane(
            &self.settings,
            self.show_preview_pane_effective(),
        ) {
            self.cancel_hover_preview_now();
        }
        self.sync_win32_resize_policy();
        cx.notify();
    }

    pub fn apply_groups(&mut self, _snap: GroupsSnapshotDto, _cx: &mut Context<Self>) {
        // 白名单 #4：历史剪贴板前端已移除分组管理 UI，保留静默兼容旧 IPC 协议不报错
    }

    pub fn apply_queue_state(&mut self, q: QueueStateDto, cx: &mut Context<Self>) {
        self.queue_state = q;
        cx.notify();
    }

    pub fn apply_window_state(&mut self, ws: WindowStatePayload, cx: &mut Context<Self>) {
        self.pinned = ws.pinned;
        self.maximized = ws.maximized;
        self.fixed_locked = ws.fixed_locked;
        self.bounds_locked = ws.lock_bounds;
        self.size_locked = ws.size_locked;
        self.sync_win32_resize_policy();
        let hwnd = win32_bridge::active_hwnd();
        win32_bridge::set_window_maximized(hwnd, self.maximized);
        cx.notify();
    }

    pub fn apply_items_snapshot(
        &mut self,
        snap: QuerySnapshotDto,
        request_seq: u64,
        cx: &mut Context<Self>,
    ) {
        if request_seq != 0 && request_seq < self.query_seq {
            return;
        }
        self.is_loading = false;
        self.total_count = snap.total;
        self.matched_count = snap.matched;
        self.pinned_count = snap.pinned_count;
        self.trash.trash_count = snap.trash_count;
        if let Some(max_it) = snap.max_items {
            self.settings.max_items = max_it;
        }

        if snap.is_page {
            let had_active_item = self.active_item().is_some();
            self.viewport
                .merge_page(snap.matched as usize, snap.offset, snap.items);
            self.clamp_list_scroll();
            if !had_active_item && self.active_item().is_some() {
                self.sync_active_preview_and_media(cx);
            }
            self.prefetch_visible_thumbs();
            cx.notify();
            return;
        }

        let outcome = plan_items_snapshot_update(
            self.viewport.first_page_slice(),
            &snap.items,
            &self.selection,
            &mut self.pin_order.pending_focus_item_id,
        );
        self.viewport
            .install_root_snapshot(snap.matched as usize, snap.offset, snap.items);
        self.selection = outcome.selection;
        if let Some(clamped) = t3k_clipboard_ui_core::state_helpers::resolve_clamped_active_index(
            self.selection.active_index,
            self.total_rows(),
        ) {
            self.selection.active_index = clamped;
        }
        self.clamp_list_scroll();
        if let Some(follow_row) = outcome.follow_row {
            self.ensure_row_visible(follow_row);
        }
        self.ensure_viewport_pages_loaded();
        self.sync_active_preview_and_media(cx);
        self.prefetch_visible_thumbs();
        cx.notify();
    }

    pub fn apply_trash_snapshot(
        &mut self,
        snap: TrashSnapshotDto,
        request_seq: u64,
        cx: &mut Context<Self>,
    ) {
        if request_seq != 0 && request_seq < self.query_seq {
            return;
        }
        self.is_loading = false;
        self.trash.trash_mode = true;
        self.trash.trash_count = snap.trash_count;
        self.trash.retention_days = snap.retention_days;
        self.total_count = snap.total;
        self.matched_count = snap.matched;
        self.viewport
            .install_root_snapshot(snap.matched as usize, 0, snap.items);
        self.selection = SelectionState::default();
        self.clamp_list_scroll();
        self.prefetch_visible_thumbs();
        self.sync_active_preview_and_media(cx);
        cx.notify();
    }

    pub fn apply_item_detail(&mut self, id: u64, raw: Value, cx: &mut Context<Self>) {
        let explicit_has_sc = raw.get("hasSidecar").and_then(Value::as_bool);
        if let Some(has_sc) = explicit_has_sc {
            if let Some(it) = self.viewport.find_by_id_mut(id) {
                it.has_sidecar = has_sc;
            }
            if let Some(d) = self.detail_item.as_mut().filter(|d| d.id == id) {
                d.has_sidecar = has_sc;
            }
        }
        if let Ok(full) = serde_json::from_value::<ClipboardItemDto>(raw)
            && full.id == id
            && (!full.preview.is_empty() || full.text.is_some() || !full.image_file.is_empty())
        {
            let mut image_file_changed = false;
            if let Some(it) = self.viewport.find_by_id_mut(id) {
                if full.text.is_some() {
                    it.text = full.text.clone();
                }
                if !full.html_file.is_empty() {
                    it.html_file = full.html_file.clone();
                }
                if !full.rtf_file.is_empty() {
                    it.rtf_file = full.rtf_file.clone();
                }
                if !full.image_file.is_empty() && it.image_file != full.image_file {
                    it.image_file = full.image_file.clone();
                    it.image_width = full.image_width;
                    it.image_height = full.image_height;
                    it.byte_size = full.byte_size;
                    image_file_changed = true;
                }
                if let Some(has_sc) = explicit_has_sc {
                    it.has_sidecar = has_sc;
                }
            }
            if self.active_item().is_some_and(|a| a.id == id) {
                if image_file_changed {
                    self.image_handles.clear_preview();
                }
                self.detail_item = Some(full);
                self.trigger_detail_media_and_files();
            }
            if image_file_changed {
                self.prefetch_visible_thumbs();
            }
        }
        cx.notify();
    }

    pub fn apply_sidecar_flags_patch(
        &mut self,
        flags: HashMap<u64, bool>,
        cx: &mut Context<Self>,
    ) {
        if flags.is_empty() {
            return;
        }
        let mut changed = false;
        for (id, has_sc) in flags {
            if let Some(it) = self.viewport.find_by_id_mut(id)
                && it.has_sidecar != has_sc
            {
                it.has_sidecar = has_sc;
                changed = true;
            }
            if let Some(ref mut detail) = self.detail_item
                && detail.id == id
                && detail.has_sidecar != has_sc
            {
                detail.has_sidecar = has_sc;
                changed = true;
            }
        }
        if changed {
            cx.notify();
        }
    }

    pub fn apply_app_meta(&mut self, map: HashMap<String, AppMetaDto>, cx: &mut Context<Self>) {
        if let Ok(mut mc) = self.media_cache.lock() {
            for (k, meta) in map {
                mc.upsert_app_meta(k, meta.name, meta.icon_data_url);
            }
        }
        cx.notify();
    }

    /// 更新边界前的纯状态记录（返回 `topmost` 标志；实际 `SetWindowPos` 由外层脱离 `AppCell` 后异步执行）
    pub fn apply_bounds_state_only(&mut self, maximized: bool, cx: &mut Context<Self>) -> bool {
        self.maximized = maximized;
        cx.notify();
        self.pinned || self.visible
    }

    pub fn apply_no_activate(&mut self, no_activate: bool, window: &Window, cx: &Context<Self>) {
        let hwnd = win32_bridge::active_hwnd();
        win32_bridge::set_no_activate_mode(hwnd, no_activate);
        if no_activate {
            self.window_focused = false;
        } else {
            let typing_focused = self.search_input.read(cx).focus_handle(cx).is_focused(window)
                || self.note_input.read(cx).focus_handle(cx).is_focused(window)
                || self.detail_editor.read(cx).focus_handle(cx).is_focused(window)
                || self.detail_viewer.read(cx).focus_handle(cx).is_focused(window)
                || self.is_typing_in_editor();
            if (typing_focused || win32_bridge::is_hwnd_foreground(hwnd))
                && win32_bridge::ensure_keyboard_focus_if_typing(hwnd)
            {
                self.window_focused = true;
            }
        }
    }

    pub fn apply_topmost(&mut self, topmost: bool) {
        let hwnd = win32_bridge::active_hwnd();
        // 对齐 main:clipboard.slint `always-on-top: true`：可见悬浮期始终维持 TopMost，
        // 避免取消图钉（仅影响失焦自动隐藏）时误撤置顶层导致剪贴板被其他窗口盖住。
        let effective_topmost = topmost || self.visible;
        win32_bridge::set_window_topmost(hwnd, effective_topmost);
    }

    pub fn focus_search_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.request_interactive_focus();
        self.search_input.update(cx, |s, cx| {
            s.focus(window, cx);
            if !s.value().is_empty() {
                s.select_all(window, cx);
            }
        });
        window.refresh();
        cx.notify();
    }

    /// 鼠标点击搜索框容器（含左图标/内边距）时主动触发交互获焦与输入聚焦（不覆写用户点击光标位置）
    pub fn focus_search_input_on_pointer_down(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.request_interactive_focus();
        let already_focused = self.search_input.read(cx).focus_handle(cx).is_focused(window);
        if !already_focused {
            self.search_input.update(cx, |s, cx| {
                s.focus(window, cx);
            });
        }
        window.refresh();
        cx.notify();
    }

    /// 鼠标点击右侧只读正文预览框（含内边距）时主动触发交互获焦与只读文本域聚焦（保障首击即支持 Ctrl+A/Ctrl+C）
    pub fn focus_detail_viewer_on_pointer_down(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.request_interactive_focus();
        let already_focused = self
            .detail_viewer
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        if !already_focused {
            self.detail_viewer.update(cx, |s, cx| {
                s.focus(window, cx);
            });
        }
        window.refresh();
        cx.notify();
    }

    pub fn set_loading(&mut self, loading: bool, cx: &mut Context<Self>) {
        self.is_loading = loading;
        cx.notify();
    }

    pub fn set_blobs_dir(&mut self, dir: PathBuf) {
        self.blobs_dir = dir.clone();
        if let Ok(mut mc) = self.media_cache.lock() {
            mc.set_blobs_dir(dir);
        }
    }

    pub fn configure_cache_budget(&mut self, max_thumbs: usize) {
        self.image_handles.set_max_thumbs(max_thumbs);
        if let Ok(mut mc) = self.media_cache.lock() {
            mc.set_max_thumbs(max_thumbs);
        }
    }

    pub fn trim_caches_tiered(
        &mut self,
        clear_preview: bool,
        keep_hot_thumbs: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        self.image_handles.trim_tiered(clear_preview, keep_hot_thumbs);
        if let Ok(mut mc) = self.media_cache.lock() {
            mc.trim_tiered(clear_preview, keep_hot_thumbs);
        }
        if clear_preview {
            self.detail_item = None;
            self.detail_file_entries.clear();
        }
        cx.notify();
    }

    pub fn collect_diagnostics(
        &self,
        last_show_us: u64,
        cold_init_us: u64,
        noto_sc_loaded: bool,
        native_drag_triggers: u64,
    ) -> DiagnosticsSnapshot {
        let (thumb_entries, max_thumbs, skipped, icon_entries) = self
            .media_cache
            .lock()
            .map(|mc| {
                (
                    mc.thumb_count(),
                    mc.max_thumbs(),
                    mc.skipped_stale_thumbs(),
                    mc.icon_count(),
                )
            })
            .unwrap_or((0, 180, 0, 0));
        DiagnosticsSnapshot {
            last_show_us,
            cold_init_us,
            font_decode_us: 0,
            noto_sc_loaded,
            thumb_cache_entries: thumb_entries,
            max_thumb_entries: max_thumbs,
            skipped_stale_thumbs: skipped,
            icon_cache_entries: icon_entries,
            native_drag_triggers,
            visible: self.visible,
            hwnd: win32_bridge::active_hwnd_raw(),
        }
    }

    pub(crate) fn sync_cached_input_placeholders(
        &mut self,
        lang_tag: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.last_synced_lang_tag = lang_tag.to_string();
        let search_ph = self.tr("searchPlaceholder");
        let note_ph = self.tr("notePlaceholder");
        self.search_input
            .update(cx, |s, cx| s.set_placeholder(search_ph, window, cx));
        self.note_input
            .update(cx, |s, cx| s.set_placeholder(note_ph, window, cx));
    }

    pub(crate) fn recompute_effective_ui_scale(&mut self) {
        let sys_ts = tools3000_win32_shell::runtime_capabilities().text_scale_factor;
        self.effective_ui_scale =
            resolve_clipboard_effective_ui_scale(self.user_ui_scale, sys_ts);
    }

    pub(crate) fn consume_decoded_media_batch(
        &mut self,
        batch: Vec<DecodedMediaResult>,
        cx: &mut Context<Self>,
    ) {
        let mut changed = false;
        for res in batch {
            match res {
                DecodedMediaResult::Thumb { key, bitmap } => {
                    let _ = self.image_handles.get_or_build_thumb(&key, &bitmap);
                    if let Ok(mut mc) = self.media_cache.lock() {
                        mc.insert_decoded(DecodedMediaResult::Thumb { key, bitmap });
                    }
                    changed = true;
                }
                DecodedMediaResult::Preview {
                    item_id,
                    key,
                    bitmap,
                } => {
                    let _ = self
                        .image_handles
                        .get_or_build_preview(item_id, &key, &bitmap);
                    if let Ok(mut mc) = self.media_cache.lock() {
                        mc.insert_decoded(DecodedMediaResult::Preview {
                            item_id,
                            key,
                            bitmap,
                        });
                    }
                    changed = true;
                }
                DecodedMediaResult::AppIcon { app_key, bitmap } => {
                    let _ = self.image_handles.get_or_build_app_icon(&app_key, &bitmap);
                    if let Ok(mut mc) = self.media_cache.lock() {
                        mc.insert_decoded(DecodedMediaResult::AppIcon { app_key, bitmap });
                    }
                    changed = true;
                }
                DecodedMediaResult::FileEntries {
                    item_id,
                    generation,
                    entries,
                } => {
                    if generation == self.detail_file_probe_gen
                        && self.active_item().is_some_and(|a| a.id == item_id)
                    {
                        self.detail_file_entries = entries;
                        changed = true;
                    }
                }
            }
        }
        if changed {
            cx.notify();
        }
    }

    pub fn sync_active_preview_and_media(&mut self, _cx: &mut Context<Self>) {
        let Some(active) = self.active_item().cloned() else {
            self.detail_item = None;
            self.detail_file_entries.clear();
            emit_clipboard_action("setActivePreviewTarget", json!({ "imageItemId": 0 }));
            return;
        };
        let img_id = if active.kind == "image" { active.id } else { 0 };
        emit_clipboard_action("setActivePreviewTarget", json!({ "imageItemId": img_id }));
        let same_active_id = self.detail_item.as_ref().is_some_and(|d| d.id == active.id);
        let need_fetch_detail = active.text.is_none() && active.kind != "image";
        if same_active_id && self.detail_is_editing {
            return;
        }
        self.detail_item = Some(active.clone());
        if !same_active_id {
            self.detail_is_editing = false;
        }
        self.trigger_detail_media_and_files();
        if need_fetch_detail {
            emit_clipboard_action("getItem", json!({ "id": active.id }));
        }
    }

    pub(crate) fn trigger_detail_media_and_files(&mut self) {
        let Some(item) = self.detail_item.clone() else {
            return;
        };
        if item.kind == "image" && !item.image_file.is_empty() {
            let dpi_scale = (self.dpi as f32 / 96.0).max(1.0);
            let max_w = (680.0 * dpi_scale).round() as u32;
            let max_h = (520.0 * dpi_scale).round() as u32;
            let key = ImageCacheKey {
                file_name: item.image_file.clone(),
                max_w: max_w.clamp(160, 1920),
                max_h: max_h.clamp(120, 1280),
            };
            if let Ok(mut mc) = self.media_cache.lock()
                && let Some(bmp) = mc.request_preview(item.id, &item.image_file, max_w, max_h) {
                    let _ = self.image_handles.get_or_build_preview(item.id, &key, &bmp);
                }
        } else if item.kind == "files" {
            let raw = item
                .text
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(item.preview.as_str());
            self.detail_file_entries = parse_file_entries(raw, false);
            if let Ok(mut mc) = self.media_cache.lock() {
                self.detail_file_probe_gen = mc.request_file_probe(item.id, raw.to_string());
            }
        } else {
            self.detail_file_entries.clear();
        }
    }

    pub fn prefetch_visible_thumbs(&mut self) {
        let rh = self.row_height_px() as f64;
        let first_row = if rh > 0.0 {
            (self.list_scroll_y.max(0.0) / rh).floor() as usize
        } else {
            0
        };
        let total = self.total_rows();
        let range = compute_prefetch_window(first_row, total, THUMB_PREFETCH_RADIUS_ROWS);
        if range.is_empty() {
            return;
        }
        let dpi_scale = (self.dpi as f32 / 96.0).max(1.0);
        let eff_scale = (dpi_scale * self.effective_ui_scale.clamp(0.85, 1.50)).max(1.0);
        let tw = (56.0 * eff_scale).round() as u32;
        let th = (40.0 * eff_scale).round() as u32;
        if let Ok(mut guard) = self.media_cache.lock() {
            guard.update_viewport_row(first_row);
            for row in range {
                if let Some(item) = self.viewport.get(row)
                    && item.kind == "image"
                    && !item.image_file.is_empty()
                {
                    let _ = guard.request_thumb(
                        row,
                        &item.image_file,
                        item.image_width,
                        item.image_height,
                        tw,
                        th,
                    );
                }
            }
        }
    }
}
