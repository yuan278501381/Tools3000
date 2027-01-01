// ── settings_view/hotkeys_and_input.rs — 全局快捷键录制、模态弹层打开与输入状态机 ──

#![allow(unused_imports)]
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::scroll::{ScrollableElement as _, Scrollbar, ScrollbarPlacement};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, Sizable as _, Size, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, hsla, point, px, AnyElement, AppContext as _, Bounds, ClipboardItem,
    Context, Div, ElementId, Entity, FocusHandle, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, PathBuilder, Pixels,
    Render, ScrollHandle, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window,
};
use serde_json::{json, Value};
use tools3000_ipc_client::{call_rpc, call_rpc_fire_and_forget};
use tools3000_settings_model::{
    action_label_en, build_domain_update_rpc_with_context, default_active_plugins, default_sub_tab,
    default_value, evaluate_dependency, evaluate_dependency_hints, find_page_by_id,
    float_stepper_from_hundredths, float_stepper_to_hundredths, is_modified,
    is_page_visible_in_sidebar_for_mode, is_setting_locked, normalize_plugin_id,
    normalize_setting_value, plugin_id_for_master_toggle, query_settings, resolve_domain_value,
    resolve_hotkey_display_name_i18n, write_dotted_value, ControlKind, DependencyEval,
    PageCategory, QueryFilter, SettingDef, SettingsViewMode, PAGES, PAGE_TABS,
};
use tools3000_todo_engine::{
    detect_microsoft_todo_local_dbs, import_from_file, import_from_microsoft_todo_sqlite,
    today_iso_date, DetectedMicrosoftTodoDb, TodoStore,
};

use crate::assets_icons::{lucide_svg, nav_icon_name};
use crate::host_router::is_ipc_connected;
use crate::i18n::{self, h_dir, is_rtl, ltr_isolate, RtlStyledExt};
use crate::ipc_errors::friendly_backend_error;
use crate::theme_bridge::{
    apply_gpui_theme, current_surface_material, detect_system_dark_mode, normalize_accent_id,
    set_current_surface_material, sync_theme_font_for_current_locale, GpuiPalette, SurfaceMaterial,
};
use crate::typography::{fpx, scale_dim, spx};
use crate::ui_primitives::{
    animated_page_enter, cache_process_icon_uri, clear_app_icon_cache, clear_search_capsule,
    desktop_status_bar, elevated_card, flat_divider, floating_shadows, get_cached_process_icon,
    hotkey_empty_prompt, hotkey_recorder_slot, hotkey_recording_prompt, kbd_combo,
    kbd_combo_compact, mono_nav_icon, paper_surface, pill_shadows, segmented_track, t3k_btn_icon,
    t3k_button, t3k_icon_button, t3k_input, t3k_input_bare, titlebar_safe_content_row, T3kButton,
    TypographyExt as _, BTN_H_COMPACT, BTN_H_STANDARD, R_CARD, R_CONTROL, TAB_H_STANDARD,
    TITLEBAR_H,
};
use crate::window_shell::{current_working_set_mb, GpuiHostDiagnostics};
use super::{
    classify_global_hotkey_safety, detect_solo_modifier, extract_shift_only_typing_key,
    is_bare_single_key_hotkey, is_valid_recorded_hotkey_combo, pages_media, pages_system,
    parse_recorded_hotkey_ex, settings_hotkey, settings_modals, sided_space_hotkey_suggestion,
    HotkeySafetyTier, RecordedHotkeyOutcome,
};
use super::primitives::*;
use super::settings_hotkey::{
    advance_double_modifier_tap, compute_recording_pause_state,
    inline_hotkey_allows_system_combos, inline_hotkey_supports_double_modifier_tap,
    RecordingPauseState,
};
use super::state::SettingsAppView;

impl SettingsAppView {
    pub(super) fn consume_matching_mouse_down_cancel(&mut self, tag: &str) -> bool {
        if let Some((prev_tag, at)) = self.mouse_down_cancelled_recording.take()
            && prev_tag == tag && at.elapsed() <= Duration::from_millis(600) {
                return true;
            }
        false
    }

    pub(in crate::views) fn cancel_hotkey_recording_from_outside_mouse_down(&mut self, cx: &mut Context<Self>) {
        if self.is_workflow_drag_recording() {
            self.cancel_workflow_drag_recording(cx);
        }
        if let Some(active_tag) = self
            .recording_hotkey
            .as_ref()
            .map(|n| format!("global:{n}"))
            .or_else(|| self.inline_hotkey_target.as_ref().map(|t| format!("inline:{t}")))
        {
            self.mouse_down_cancelled_recording = Some((active_tag, std::time::Instant::now()));
            self.cancel_hotkey_recording(cx);
        } else {
            self.mouse_down_cancelled_recording = None;
        }
    }

    pub(in crate::views) fn is_workflow_drag_recording(&self) -> bool {
        self.ui_strings
            .get("wf_recording_drag_id")
            .is_some_and(|s| !s.is_empty())
    }

    pub(in crate::views) fn is_workflow_editor_drag_zone_active(&self) -> bool {
        if !self.wf_create_open || self.active_page != "workflows" {
            return false;
        }
        let draft_input = self
            .ui_strings
            .get("wf_draft_input")
            .map(String::as_str)
            .unwrap_or(self.wf_new_input)
            .trim();
        if draft_input != "region_capture" {
            return false;
        }
        self.ui_flags
            .get("wf_advanced_open")
            .copied()
            .unwrap_or(false)
            || self
                .ui_flags
                .get("wf_editor_drag_hovered")
                .copied()
                .unwrap_or(false)
    }

    /// 幂等同步全局静默录制状态到 C++ 后端（同时管控键盘热键、原生录键、鼠标手势/拖框/改键与 WindowKit Alt-Drag）
    pub(in crate::views) fn sync_recording_pause_state(&mut self) {
        let desired = compute_recording_pause_state(
            self.window_active,
            self.recording_hotkey.as_deref(),
            self.inline_hotkey_target.as_deref(),
            self.is_workflow_drag_recording(),
            self.is_workflow_editor_drag_zone_active(),
        );
        if desired == self.last_sent_recording_pause {
            return;
        }
        self.last_sent_recording_pause = desired;
        if is_ipc_connected() {
            call_rpc_fire_and_forget("settings", "hotkey.setPaused", desired.to_rpc_params());
        }
    }

    /// 进入动作流卡片行内拖框录制态（强制聚焦根容器支持 Esc 取消，并同步静默后端鼠标钩子与 WindowKit）
    pub(in crate::views) fn begin_workflow_drag_recording(
        &mut self,
        wf_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.recording_hotkey = None;
        self.inline_hotkey_target = None;
        self.inline_hotkey_allow_single = false;
        self.last_mod_tap = None;
        self.mouse_down_cancelled_recording = None;
        self.window_active = true;
        self.ui_strings.insert("wf_recording_drag_id".into(), wf_id);
        window.focus(&self.root_focus_handle, cx);
        self.sync_recording_pause_state();
        cx.notify();
    }

    /// 退出动作流卡片行内拖框录制态并幂等恢复后端鼠标钩子
    pub(in crate::views) fn cancel_workflow_drag_recording(&mut self, cx: &mut Context<Self>) {
        let had = self.ui_strings.remove("wf_recording_drag_id").is_some();
        self.sync_recording_pause_state();
        if had {
            cx.notify();
        }
    }

    /// 切页 / 失焦 / 隐藏 / 关闭时一次性清理全部快捷键与拖框录制态，并保证后端 100% 幂等恢复
    pub(in crate::views) fn cancel_all_input_recordings(&mut self, cx: &mut Context<Self>) {
        let had_drag = self.ui_strings.remove("wf_recording_drag_id").is_some();
        self.ui_flags.insert("wf_editor_drag_hovered".into(), false);
        self.cancel_hotkey_recording(cx);
        self.sync_recording_pause_state();
        if had_drag {
            cx.notify();
        }
    }

    pub(in crate::views) fn begin_hotkey_recording(
        &mut self,
        hotkey_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.consume_matching_mouse_down_cancel(&format!("global:{hotkey_name}")) {
            return;
        }
        self.ui_strings.remove("wf_recording_drag_id");
        self.inline_hotkey_target = None;
        self.inline_hotkey_allow_single = false;
        self.last_mod_tap = None;
        self.window_active = true;
        self.recording_hotkey = Some(hotkey_name.clone());
        window.focus(&self.root_focus_handle, cx);
        self.sync_recording_pause_state();
        let disp = resolve_hotkey_display_name_i18n(&hotkey_name, &i18n::current_settings_i18n());
        self.toast_text = Some((
            fmt_bilingual(
                "正在录制「{{name}}」，请按下目标组合键或双击 Ctrl/Alt/Shift（Backspace 清空 · Esc 取消）",
                "Recording \"{{name}}\": press target shortcut or double-tap Ctrl/Alt/Shift (Backspace to clear · Esc to cancel)",
                &[("name", disp.as_str())],
            ),
            false,
        ));
        cx.notify();
    }

    /// 通用内联录键器入口（供动作流、窗口管理、截图内 5 键、手势热键、触发角、改键、对话框、远控与搜索预览统一调用）
    pub(in crate::views) fn begin_inline_hotkey_recording(
        &mut self,
        target: impl Into<String>,
        allow_single_key: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let t = target.into();
        if self.consume_matching_mouse_down_cancel(&format!("inline:{t}")) {
            return;
        }
        self.ui_strings.remove("wf_recording_drag_id");
        self.recording_hotkey = None;
        self.last_mod_tap = None;
        let allow_mouse = pages_media::capture_toolbar::inline_hotkey_allows_mouse_button(&t);
        let supports_double_mod =
            inline_hotkey_supports_double_modifier_tap(&t, allow_single_key);
        self.window_active = true;
        self.inline_hotkey_target = Some(t);
        self.inline_hotkey_allow_single = allow_single_key;
        window.focus(&self.root_focus_handle, cx);
        self.sync_recording_pause_state();
        self.toast_text = Some((
            if allow_mouse {
                i18n::t_or_str("", "正在录制快捷键，请按下键盘按键、鼠标中键或侧键（Backspace 清空 · Esc 取消）", "Recording shortcut: press key, middle click, or mouse X1/X2 (Backspace to clear · Esc to cancel)")
            } else if supports_double_mod {
                i18n::t_or_str("", "正在录制快捷键，请按下目标组合键或双击 Ctrl/Alt/Shift（Backspace 清空 · Esc 取消）", "Recording shortcut: press target combo or double-tap Ctrl/Alt/Shift (Backspace to clear · Esc to cancel)")
            } else {
                i18n::t_or_str("", "正在录制快捷键，请按下目标按键组合（Backspace 清空 · Esc 取消）", "Recording shortcut: press target key combo (Backspace to clear · Esc to cancel)")
            },
            false,
        ));
        cx.notify();
    }

    /// 统一构造高危常用全局热键（`DangerousCommon`）的二次确认弹窗标题与正文（#475 方案 B）：
    /// - 纯 `Shift + 字母`：明确提示将导致无法直接输入对应大写字母，并推荐 `Alt+键` / `Ctrl+Shift+键`；
    /// - 纯 `Shift + 数字/空格/标点`：明确提示将拦截日常打字中的对应输入，并给出替代建议；
    /// - 单 `Ctrl + 高频编辑键`：提示将覆盖页内查找、复制粘贴等通用快捷操作。
    pub(super) fn build_dangerous_hotkey_confirm_copy(combo: &str, target_name: &str) -> (String, String) {
        if let Some(key) = extract_shift_only_typing_key(combo) {
            let title = i18n::t_or_str(
                "",
                "确认强制绑定高危 Shift 组合键",
                "Confirm High-Risk Shift Shortcut",
            );
            let is_ascii_letter =
                key.len() == 1 && key.as_bytes().first().is_some_and(u8::is_ascii_alphabetic);
            let message = if is_ascii_letter {
                fmt_bilingual(
                    "将 {{combo}} 设为「{{name}}」的全局热键会导致日常无法直接输入大写字母 {{key}}，建议改用 Alt+{{key}} 或 Ctrl+Shift+{{key}}。确定仍要强制绑定吗？",
                    "Binding {{combo}} globally to \"{{name}}\" will prevent typing uppercase {{key}} in daily use. Consider Alt+{{key}} or Ctrl+Shift+{{key}} instead. Force bind anyway?",
                    &[("combo", combo), ("name", target_name), ("key", key.as_str())],
                )
            } else {
                fmt_bilingual(
                    "将 {{combo}} 设为「{{name}}」的全局热键会拦截日常打字中的 {{combo}} 输入，建议改用 Alt+{{key}} 或 Ctrl+Shift+{{key}}。确定仍要强制绑定吗？",
                    "Binding {{combo}} globally to \"{{name}}\" will intercept {{combo}} during normal typing. Consider Alt+{{key}} or Ctrl+Shift+{{key}} instead. Force bind anyway?",
                    &[("combo", combo), ("name", target_name), ("key", key.as_str())],
                )
            };
            (title, message)
        } else {
            let title = i18n::t_or_str(
                "",
                "确认绑定常用通用快捷键",
                "Confirm Common Shortcut Binding",
            );
            let message = fmt_bilingual(
                "{{combo}} 是系统与所有软件的通用常用快捷键，设为「{{name}}」的全局热键将覆盖页内查找、复制粘贴等基础操作。确定仍要强制绑定吗？",
                "{{combo}} is a universal shortcut across Windows and apps. Binding it globally to \"{{name}}\" will override basic actions like find, copy, or save. Force bind anyway?",
                &[("combo", combo), ("name", target_name)],
            );
            (title, message)
        }
    }

    pub(in crate::views) fn finish_inline_hotkey_recording(
        &mut self,
        target: &str,
        combo: &str,
        cx: &mut Context<Self>,
    ) {
        self.inline_hotkey_target = None;
        self.inline_hotkey_allow_single = false;
        self.last_mod_tap = None;
        self.mouse_down_cancelled_recording = None;
        self.sync_recording_pause_state();
        if !combo.is_empty() && !is_valid_recorded_hotkey_combo(combo) {
            cx.notify();
            return;
        }
        if !combo.is_empty()
            && inline_hotkey_blocks_hard_reserved(target)
            && classify_global_hotkey_safety(combo) == HotkeySafetyTier::HardBlocked
        {
            self.toast_text = Some((
                fmt_bilingual(
                    "已拦截系统核心保留快捷键 {{combo}}，禁止设为全局热键",
                    "Blocked system-reserved shortcut {{combo}}; cannot be bound globally",
                    &[("combo", combo)],
                ),
                true,
            ));
            cx.notify();
            return;
        }
        if let Some(wf_id) = target.strip_prefix("workflow:") {
            let wf_label = self
                .workflows_catalog
                .iter()
                .find(|w| w.get("id").and_then(Value::as_str) == Some(wf_id))
                .and_then(|w| w.get("name").and_then(Value::as_str))
                .map(str::to_string)
                .unwrap_or_else(|| wf_id.to_string());
            if !combo.is_empty()
                && classify_global_hotkey_safety(combo) == HotkeySafetyTier::DangerousCommon
            {
                let (modal_title, modal_msg) =
                    Self::build_dangerous_hotkey_confirm_copy(combo, wf_label.as_str());
                self.open_confirm_modal(
                    modal_title,
                    modal_msg,
                    i18n::t_or_str("", "仍要强制绑定", "Force Bind Anyway"),
                    true,
                    "workflow.setHotkey",
                    json!({
                        "id": wf_id,
                        "hotkey": combo,
                        "allowDangerousCommon": true
                    }),
                    fmt_bilingual(
                        "已将「{{name}}」强制绑定为 {{combo}}",
                        "Force-bound \"{{name}}\" to {{combo}}",
                        &[("name", wf_label.as_str()), ("combo", combo)],
                    ),
                    "workflows",
                    cx,
                );
                return;
            }
            for item in &mut self.workflows_catalog {
                if item.get("id").and_then(Value::as_str) == Some(wf_id)
                    && let Some(obj) = item.as_object_mut() {
                        obj.insert("hotkey".into(), json!(combo));
                    }
            }
            let toast_msg = if combo.is_empty() {
                fmt_bilingual(
                    "已清空「{{name}}」快捷键",
                    "Cleared shortcut for \"{{name}}\"",
                    &[("name", wf_label.as_str())],
                )
            } else if combo.eq_ignore_ascii_case("Ctrl+Space") {
                fmt_bilingual(
                    "已将「{{name}}」绑定为 {{combo}}（已由底层钩子接管系统默认中英文切换键）",
                    "Bound \"{{name}}\" to {{combo}} (system IME toggle overridden by low-level hook)",
                    &[("name", wf_label.as_str()), ("combo", combo)],
                )
            } else {
                fmt_bilingual(
                    "已将「{{name}}」绑定为 {{combo}}",
                    "Bound \"{{name}}\" to {{combo}}",
                    &[("name", wf_label.as_str()), ("combo", combo)],
                )
            };
            if is_ipc_connected() {
                self.invoke_host_action_and_refresh(
                    "workflow.setHotkey",
                    json!({ "id": wf_id, "hotkey": combo }),
                    toast_msg,
                    "workflows",
                    cx,
                );
            } else {
                self.toast_text = Some((toast_msg, false));
            }
            cx.notify();
            return;
        }
        if let Some(hk_field) = target.strip_prefix("wm-hk:")
            && !combo.is_empty()
                && classify_global_hotkey_safety(combo) == HotkeySafetyTier::DangerousCommon
            {
                let (target_label, rpc_method, payload) = if hk_field == "openWorkspaceHub" {
                    (
                        i18n::t_or_str("", "工作区中枢", "Workspace Hub"),
                        "hotkey.rebind",
                        json!({
                            "name": "WindowKit: Open Workspace Hub",
                            "hotkey": combo,
                            "allowDangerousCommon": true
                        }),
                    )
                } else if hk_field == "sameAppHotkey" {
                    (
                        i18n::t_or_str("", "同应用窗口速切", "Same-App Quick Switch"),
                        "windowManager.updateSettings",
                        json!({ "settings": { "quickSwitch": { "sameAppHotkey": combo } } }),
                    )
                } else {
                    let mut hk_obj = self
                        .domains
                        .get("window_manager")
                        .and_then(|d| d.pointer("/settings/hotkeys"))
                        .and_then(Value::as_object)
                        .cloned()
                        .unwrap_or_default();
                    hk_obj.insert(hk_field.to_string(), json!(combo));
                    (
                        i18n::t_or_str("", "窗口管理热键", "WindowKit Shortcut"),
                        "windowManager.updateSettings",
                        json!({ "settings": { "hotkeys": hk_obj } }),
                    )
                };
                let (modal_title, modal_msg) =
                    Self::build_dangerous_hotkey_confirm_copy(combo, target_label.as_str());
                self.open_confirm_modal(
                    modal_title,
                    modal_msg,
                    i18n::t_or_str("", "仍要强制绑定", "Force Bind Anyway"),
                    true,
                    rpc_method,
                    payload,
                    fmt_bilingual(
                        "已将「{{name}}」强制绑定为 {{combo}}",
                        "Force-bound \"{{name}}\" to {{combo}}",
                        &[("name", target_label.as_str()), ("combo", combo)],
                    ),
                    "window_manager",
                    cx,
                );
                return;
            }
        if let Some(setting_id) = target.strip_prefix("setting:") {
            if let Some(def) = tools3000_settings_model::find_setting_by_id(setting_id) {
                self.commit_setting(def, json!(combo), cx);
            }
        } else if let Some(input_key) = target.strip_prefix("input:") {
            self.ui_strings
                .insert(format!("recorded_hk:{input_key}"), combo.to_string());
        } else {
            self.ui_strings
                .insert(format!("recorded_hk:{target}"), combo.to_string());
        }
        self.toast_text = Some((
            pages_media::capture_toolbar::format_inline_recorded_toast(target, combo),
            false,
        ));
        cx.notify();
    }

    pub(in crate::views) fn cancel_hotkey_recording(&mut self, cx: &mut Context<Self>) {
        let had = self.recording_hotkey.take().is_some() || self.inline_hotkey_target.take().is_some();
        self.last_mod_tap = None;
        self.inline_hotkey_allow_single = false;
        self.sync_recording_pause_state();
        if had {
            self.toast_text = Some((
                i18n::t_or_str("", "已取消快捷键录制", "Cancelled shortcut recording"),
                false,
            ));
            cx.notify();
        }
    }

    pub(in crate::views) fn apply_hotkey_binding(
        &mut self,
        hotkey_name: &str,
        combo: &str,
        cx: &mut Context<Self>,
    ) {
        self.recording_hotkey = None;
        self.last_mod_tap = None;
        self.mouse_down_cancelled_recording = None;
        let disp = resolve_hotkey_display_name_i18n(hotkey_name, &i18n::current_settings_i18n());
        self.sync_recording_pause_state();

        // 全局热键高危键分级拦截：非法保留虚键 (如 0xE8/0xFF) 与 HardBlocked 直接拒绝；DangerousCommon 弹二次确认框
        if !combo.is_empty() {
            if !is_valid_recorded_hotkey_combo(combo) {
                cx.notify();
                return;
            }
            match classify_global_hotkey_safety(combo) {
                HotkeySafetyTier::HardBlocked => {
                    self.toast_text = Some((
                        fmt_bilingual(
                            "已拦截系统核心保留快捷键 {{combo}}，禁止设为全局热键",
                            "Blocked system-reserved shortcut {{combo}}; cannot be bound globally",
                            &[("combo", combo)],
                        ),
                        true,
                    ));
                    cx.notify();
                    return;
                }
                HotkeySafetyTier::DangerousCommon => {
                    let (modal_title, modal_msg) =
                        Self::build_dangerous_hotkey_confirm_copy(combo, disp.as_str());
                    self.open_confirm_modal(
                        modal_title,
                        modal_msg,
                        i18n::t_or_str("", "仍要强制绑定", "Force Bind Anyway"),
                        true,
                        "hotkey.rebind",
                        json!({
                            "name": hotkey_name,
                            "hotkey": combo,
                            "allowDangerousCommon": true
                        }),
                        fmt_bilingual(
                            "已将「{{name}}」强制绑定为 {{combo}}",
                            "Force-bound \"{{name}}\" to {{combo}}",
                            &[("name", disp.as_str()), ("combo", combo)],
                        ),
                        "hotkeys",
                        cx,
                    );
                    return;
                }
                HotkeySafetyTier::Safe => {}
            }
        }

        let dom = self.domains.entry("hotkeys".to_string()).or_insert_with(|| json!({}));
        write_dotted_value(dom, hotkey_name, json!(combo));
        self.sticky.pin_by_hotkey_name(hotkey_name);
        for item in &mut self.hotkeys_list {
            if item.get("name").and_then(Value::as_str) == Some(hotkey_name)
                && let Some(obj) = item.as_object_mut() {
                    obj.insert("shortcut".into(), json!(combo));
                }
        }
        if is_ipc_connected() {
            let label = if combo.is_empty() {
                fmt_bilingual(
                    "已清空「{{name}}」快捷键",
                    "Cleared shortcut for \"{{name}}\"",
                    &[("name", disp.as_str())],
                )
            } else if combo.eq_ignore_ascii_case("Ctrl+Space") {
                fmt_bilingual(
                    "已将「{{name}}」绑定为 {{combo}}（已由底层钩子接管系统默认中英文切换键）",
                    "Bound \"{{name}}\" to {{combo}} (system IME toggle overridden by low-level hook)",
                    &[("name", disp.as_str()), ("combo", combo)],
                )
            } else {
                fmt_bilingual(
                    "已将「{{name}}」绑定为 {{combo}}",
                    "Bound \"{{name}}\" to {{combo}}",
                    &[("name", disp.as_str()), ("combo", combo)],
                )
            };
            self.invoke_host_action_and_refresh(
                "hotkey.rebind",
                json!({ "name": hotkey_name, "hotkey": combo }),
                label,
                "hotkeys",
                cx,
            );
        } else {
            self.toast_text = Some((
                if combo.is_empty() {
                    fmt_bilingual(
                        "预览清空「{{name}}」快捷键",
                        "Preview cleared shortcut for \"{{name}}\"",
                        &[("name", disp.as_str())],
                    )
                } else if combo.eq_ignore_ascii_case("Ctrl+Space") {
                    fmt_bilingual(
                        "预览绑定「{{name}}」为 {{combo}}（联机后将由底层钩子接管系统默认中英文切换键）",
                        "Preview bound \"{{name}}\" to {{combo}} (low-level hook activates when connected)",
                        &[("name", disp.as_str()), ("combo", combo)],
                    )
                } else {
                    fmt_bilingual(
                        "预览绑定「{{name}}」为 {{combo}}",
                        "Preview bound \"{{name}}\" to {{combo}}",
                        &[("name", disp.as_str()), ("combo", combo)],
                    )
                },
                false,
            ));
        }
        cx.notify();
    }

    /// 通用防误触确认模态窗入口
    #[allow(clippy::too_many_arguments)]
    pub(in crate::views) fn open_confirm_modal(
        &mut self,
        title: impl Into<String>,
        message: impl Into<String>,
        confirm_label: impl Into<String>,
        danger: bool,
        rpc_method: impl Into<String>,
        payload: Value,
        success_msg: impl Into<String>,
        refresh_page: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        self.active_modal = Some(ActiveModal::Confirm {
            title: title.into(),
            message: message.into(),
            confirm_label: confirm_label.into(),
            danger,
            rpc_method: rpc_method.into(),
            payload,
            success_msg: success_msg.into(),
            refresh_page: refresh_page.into(),
        });
        cx.notify();
    }

    /// 通用运行中窗口 / 常用软件拾取模态窗入口（附原生屏幕准星抓窗 + 22 款预设）
    pub(in crate::views) fn open_window_picker_modal(
        &mut self,
        target_tag: impl Into<String>,
        title: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        self.ui_strings.insert("wp_tab".into(), "running".into());
        self.fetch_rpc_into("_open_windows", "window.getOpenWindows", json!({}), cx);
        self.active_modal = Some(ActiveModal::WindowPicker {
            target_tag: target_tag.into(),
            title: title.into(),
        });
        cx.notify();
    }

    /// 启动 C++ 原生屏幕准星吸管抓窗（自动暂隐设置窗 -> 高亮目标窗口外框 -> 左键锁定并恢复）
    pub(in crate::views) fn start_native_screen_window_pick(
        &mut self,
        target_tag: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        if !is_ipc_connected() {
            self.toast_text = Some((
                i18n::t_or_str(
                    "",
                    "独立预览模式无法使用原生屏幕抓窗，请从主程序启动",
                    "Native screen window picker is unavailable in standalone preview. Launch via main app.",
                ),
                true,
            ));
            cx.notify();
            return;
        }
        self.ui_strings
            .insert("screen_pick_target".into(), target_tag.into());
        self.ui_flags.insert("screen_picking".into(), true);
        call_rpc_fire_and_forget(
            "settings",
            "window.startScreenPick",
            json!({ "timeoutMs": 60000 }),
        );
        self.toast_text = Some((
            i18n::t_or_str(
                "",
                "屏幕抓窗已开启：移至目标软件窗口高亮外框后左键选中（右键或 Esc 取消）",
                "Screen window picker active: hover a target window and left-click to pick (right-click or Esc to cancel)",
            ),
            false,
        ));
        cx.notify();
    }

    /// 取消进行中的原生屏幕准星抓窗会话
    pub(in crate::views) fn cancel_native_screen_window_pick(&mut self, cx: &mut Context<Self>) {
        let was_picking = self
            .ui_flags
            .get("screen_picking")
            .copied()
            .unwrap_or(false);
        self.ui_flags.insert("screen_picking".into(), false);
        self.ui_strings.remove("screen_pick_target");
        if was_picking && is_ipc_connected() {
            call_rpc_fire_and_forget(
                "settings",
                "window.cancelScreenPick",
                json!({ "reason": "cancelled" }),
            );
        }
        cx.notify();
    }

    /// 单条全局热键按应用排除弹窗入口
    pub(in crate::views) fn open_hotkey_exclusion_modal(&mut self, hotkey_name: impl Into<String>, cx: &mut Context<Self>) {
        self.fetch_rpc_into("_hotkey_exclusions", "hotkey.getExclusions", json!({}), cx);
        self.fetch_rpc_into("_open_windows", "window.getOpenWindows", json!({}), cx);
        self.active_modal = Some(ActiveModal::HotkeyExclusion {
            hotkey_name: hotkey_name.into(),
        });
        cx.notify();
    }

    pub(super) fn handle_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        // 1. 快捷键录制态优先级最高（同时支持全局热键与内联录键、Backspace 清空与 Double+Ctrl/Alt/Shift）
        if let Some(hk_name) = self.recording_hotkey.clone() {
            if key == "escape" {
                self.cancel_hotkey_recording(cx);
                return;
            }
            if key == "backspace"
                && !ev.keystroke.modifiers.control
                && !ev.keystroke.modifiers.alt
                && !ev.keystroke.modifiers.shift
            {
                self.apply_hotkey_binding(&hk_name, "", cx);
                return;
            }
            if let Some(mod_name) = detect_solo_modifier(ev) {
                let (double_combo, next_pending) =
                    advance_double_modifier_tap(self.last_mod_tap, mod_name, std::time::Instant::now());
                self.last_mod_tap = next_pending;
                if let Some(combo) = double_combo {
                    self.apply_hotkey_binding(&hk_name, &combo, cx);
                    return;
                }
                self.toast_text = Some((
                    fmt_bilingual(
                        "再按一次 {{mod}} 即可录制为 Double+{{mod}}，或直接配合其他键按下",
                        "Press {{mod}} again to bind Double+{{mod}}, or press another key together",
                        &[("mod", mod_name)],
                    ),
                    false,
                ));
                cx.notify();
                return;
            }
            match parse_recorded_hotkey_ex(ev, false) {
                RecordedHotkeyOutcome::Combo(combo) => {
                    self.apply_hotkey_binding(&hk_name, &combo, cx);
                }
                RecordedHotkeyOutcome::RejectedBareTypingKey(key_token) => {
                    self.toast_text = Some((
                        fmt_bilingual(
                            "不能单独绑定普通输入键 {{key}}，请搭配 Ctrl / Alt / Win（或按 Shift+{{key}} 确认高危绑定）",
                            "Cannot bind bare typing key {{key}} alone. Combine with Ctrl / Alt / Win (or press Shift+{{key}} to confirm a high-risk binding)",
                            &[("key", key_token.as_str())],
                        ),
                        true,
                    ));
                    cx.notify();
                }
                RecordedHotkeyOutcome::IgnoreModifierOnly => {}
            }
            return;
        }
        if let Some(target) = self.inline_hotkey_target.clone() {
            if key == "escape" {
                self.cancel_hotkey_recording(cx);
                return;
            }
            if key == "backspace"
                && !ev.keystroke.modifiers.control
                && !ev.keystroke.modifiers.alt
                && !ev.keystroke.modifiers.shift
            {
                self.finish_inline_hotkey_recording(&target, "", cx);
                return;
            }
            if inline_hotkey_supports_double_modifier_tap(&target, self.inline_hotkey_allow_single)
                && let Some(mod_name) = detect_solo_modifier(ev) {
                    let (double_combo, next_pending) = advance_double_modifier_tap(
                        self.last_mod_tap,
                        mod_name,
                        std::time::Instant::now(),
                    );
                    self.last_mod_tap = next_pending;
                    if let Some(combo) = double_combo {
                        self.finish_inline_hotkey_recording(&target, &combo, cx);
                        return;
                    }
                    self.toast_text = Some((
                        fmt_bilingual(
                            "再按一次 {{mod}} 即可录制为 Double+{{mod}}，或直接配合其他键按下",
                            "Press {{mod}} again to bind Double+{{mod}}, or press another key together",
                            &[("mod", mod_name)],
                        ),
                        false,
                    ));
                    cx.notify();
                    return;
                }
            match parse_recorded_hotkey_ex(ev, self.inline_hotkey_allow_single) {
                RecordedHotkeyOutcome::Combo(combo) => {
                    if combo == "Win" && !inline_hotkey_allows_system_combos(&target) {
                        return;
                    }
                    self.finish_inline_hotkey_recording(&target, &combo, cx);
                }
                RecordedHotkeyOutcome::RejectedBareTypingKey(key_token) => {
                    self.toast_text = Some((
                        fmt_bilingual(
                            "不能单独绑定普通输入键 {{key}}，请搭配 Ctrl / Alt / Win（或按 Shift+{{key}} 确认高危绑定）",
                            "Cannot bind bare typing key {{key}} alone. Combine with Ctrl / Alt / Win (or press Shift+{{key}} to confirm a high-risk binding)",
                            &[("key", key_token.as_str())],
                        ),
                        true,
                    ));
                    cx.notify();
                }
                RecordedHotkeyOutcome::IgnoreModifierOnly => {}
            }
            return;
        }
        // 1.2 动作流卡片行内拖框录制态按 Esc 立即取消并恢复后端鼠标钩子
        if key == "escape" && self.is_workflow_drag_recording() {
            self.cancel_workflow_drag_recording(cx);
            return;
        }
        // 在按键统计页按下任意键（含 CapsLock/NumLock/ScrollLock）时即时同步锁定灯
        if self.active_page == "stats" && is_ipc_connected() {
            let low = key.to_ascii_lowercase();
            if matches!(low.as_str(), "capslock" | "numlock" | "scrolllock") {
                self.fetch_rpc_into("_stats_locks", "stats.getKeyboardLockStates", json!({}), cx);
            }
        }
        // 1.5 顶栏弹出浮卡或设置下拉器打开时按 Esc 优先优雅关闭
        if self.active_topbar_popover.is_some() && key == "escape" {
            self.active_topbar_popover = None;
            cx.notify();
            return;
        }
        if self.handle_choice_dropdown_key_down(key, window, cx) {
            return;
        }
        // 1.52 翻译页内「添加翻译服务」分组面板打开时按 Esc 关闭
        if key == "escape"
            && self
                .ui_flags
                .get("tr_add_picker_open")
                .copied()
                .unwrap_or(false)
        {
            self.ui_flags.insert("tr_add_picker_open".into(), false);
            cx.notify();
            return;
        }
        // 1.55 若正在执行原生屏幕准星抓窗，按 Esc 优先取消抓窗
        if key == "escape"
            && self
                .ui_flags
                .get("screen_picking")
                .copied()
                .unwrap_or(false)
        {
            self.cancel_native_screen_window_pick(cx);
            return;
        }
        // 1.6 手势规则居中编辑弹窗打开时按 Esc：若正在全屏录制先取消录制，否则优雅关闭弹窗
        if self.gesture_editor_open && key == "escape" {
            let rec = self
                .ui_flags
                .get("gst_screen_recording")
                .copied()
                .unwrap_or(false);
            if rec {
                self.ui_flags.insert("gst_screen_recording".into(), false);
                if is_ipc_connected() {
                    call_rpc_fire_and_forget("settings", "gesture.cancelScreenRecord", json!({}));
                }
                cx.notify();
            } else {
                self.close_gesture_editor(cx);
            }
            return;
        }
        // 1.65 动作流 / 快捷短语可拖动居中编辑弹窗打开时按 Esc 优雅关闭（保留底层列表滚动位置）
        if self.wf_create_open && key == "escape" { self.close_workflow_editor_modal(window, cx); return; }
        if self.te_form_open && key == "escape" { self.close_text_expander_modal(cx); return; }
        // 2. 模态窗打开时按 Esc 立即关闭，Onboarding 支持左右方向键切步；L3 审批弹窗在 500ms 内禁止 Enter/Space 误触确认
        if let Some(modal) = self.active_modal.clone() {
            if let ActiveModal::WorkflowApproval(ref draft_id) = modal {
                if key == "enter" || key == "space" || key == " " {
                    if self.is_active_workflow_approval_in_cooldown() {
                        self.toast_text =
                            Some((friendly_backend_error("E_APPROVAL_CALMDOWN_ACTIVE"), true));
                        cx.notify();
                    }
                    // 即使超出 500ms，也不允许通过回车/空格直接放行高危操作（防键盘连击误授权）
                    return;
                }
                if key == "escape" {
                    self.modal_backdrop_guard.reset();
                    self.reject_workflow_approval_draft(draft_id, cx);
                    return;
                }
            }
            if key == "escape" {
                self.modal_backdrop_guard.reset();
                match &modal {
                    ActiveModal::WhatsNew => {
                        if is_ipc_connected() {
                            call_rpc_fire_and_forget("settings", "app.markChangelogSeen", json!({}));
                        }
                        self.active_modal = None;
                    }
                    ActiveModal::Feedback => {
                        self.clear_feedback_heavy_cache();
                        self.active_modal = None;
                    }
                    ActiveModal::WindowPicker { target_tag, .. } => {
                        if let Some(hk_name) = target_tag.strip_prefix("hotkey_excl:") {
                            self.cancel_native_screen_window_pick(cx);
                            self.active_modal = Some(ActiveModal::HotkeyExclusion {
                                hotkey_name: hk_name.to_string(),
                            });
                        } else {
                            self.active_modal = None;
                        }
                    }
                    ActiveModal::DataDirMigration(_) => {
                        if !self
                            .ui_flags
                            .get(settings_modals::FLAG_DATA_DIR_MIGRATING)
                            .copied()
                            .unwrap_or(false)
                        {
                            self.active_modal = None;
                        }
                    }
                    _ => {
                        self.active_modal = None;
                    }
                }
                cx.notify();
                return;
            }
            if let ActiveModal::Onboarding { step } = modal {
                if key == "right" && step < 4 {
                    self.active_modal = Some(ActiveModal::Onboarding { step: step + 1 });
                    cx.notify();
                    return;
                }
                if key == "left" && step > 0 {
                    self.active_modal = Some(ActiveModal::Onboarding { step: step - 1 });
                    cx.notify();
                    return;
                }
            }
        }
        // 3. Ctrl+B 切换左侧栏展开/收起
        if ev.keystroke.modifiers.control && !ev.keystroke.modifiers.alt && key.eq_ignore_ascii_case("b") {
            let cur_collapsed = self
                .sidebar_user_collapsed
                .unwrap_or(window.viewport_size().width < px(900.0));
            self.sidebar_user_collapsed = Some(!cur_collapsed);
            cx.notify();
            return;
        }
        // 4. Ctrl+K 展开左侧栏并聚焦全局搜索框
        if ev.keystroke.modifiers.control && !ev.keystroke.modifiers.alt && key.eq_ignore_ascii_case("k") {
            self.sidebar_user_collapsed = Some(false);
            let focus_handle = self.search_input.read(cx).focus_handle(cx);
            window.focus(&focus_handle, cx);
            cx.notify();
            return;
        }
        // 5. Ctrl+= / Ctrl+- / Ctrl+0 快捷实时调整全局界面缩放并持久化至 /general/uiScale
        let mods = &ev.keystroke.modifiers;
        if let Some(delta) = crate::typography::parse_ui_scale_shortcut_delta(key, mods.control, mods.alt, mods.shift, mods.platform) {
            let next_pref = tools3000_design_tokens::ui_scale::step_ui_scale_pref(crate::typography::current_ui_scale_factor(), delta);
            let dom = self.domains.entry("general".into()).or_insert_with(|| json!({}));
            write_dotted_value(dom, "uiScale", json!(next_pref));
            crate::theme_bridge::apply_appearance_ui_scale_update(&next_pref, Some(window), cx);
            if is_ipc_connected() {
                call_rpc_fire_and_forget("settings", "general.updateSettings", json!({ "uiScale": next_pref }));
            }
            self.toast_text = Some((crate::theme_bridge::format_ui_scale_toast_label(&next_pref, crate::typography::current_ui_scale_factor()), false));
            cx.notify();
        }
    }

    /// 幂等同步已缓存单行输入框的多语言占位符（O(1) 相等短路，常态 0 重绘，热切语言首帧即刻刷新）
    pub(in crate::views) fn sync_cached_input_placeholder(
        &mut self,
        key: &str,
        ent: &Entity<InputState>,
        next: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.text_input_placeholders.get(key) != Some(&next) {
            ent.update(cx, |st, cx| st.set_placeholder(next.clone(), window, cx));
            self.text_input_placeholders.insert(key.to_string(), next);
        }
    }

    /// 幂等同步已缓存多行文本域的多语言占位符（O(1) 相等短路，常态 0 重绘，热切语言首帧即刻刷新）
    pub(in crate::views) fn sync_cached_textarea_placeholder(
        &mut self,
        key: &str,
        ent: &Entity<TextareaState>,
        next: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.textarea_placeholders.get(key) != Some(&next) {
            ent.update(cx, |st, cx| st.set_placeholder(next.clone(), window, cx));
            self.textarea_placeholders.insert(key.to_string(), next);
        }
    }

    /// 按键名惰性获取或创建通用动态文本输入框（统一缓存于 self.text_inputs，供各工具页与异步浏览回填共用）
    pub(in crate::views) fn get_or_create_input(
        &mut self,
        key: &str,
        placeholder: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let ph = i18n::tr_zh(placeholder);
        if let Some(existing) = self.text_inputs.get(key).cloned() {
            self.sync_cached_input_placeholder(key, &existing, ph, window, cx);
            return existing;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(ph.clone()));
        if key == "gst-search-query" {
            let sub = cx.subscribe_in(&input, window, |this, state, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.gesture_search_query = state.read(cx).value().to_string();
                    cx.notify();
                }
            });
            self._subscriptions.push(sub);
        }
        self.text_inputs.insert(key.to_string(), input.clone());
        self.text_input_placeholders.insert(key.to_string(), ph);
        input
    }

    /// 惰性创建通用多行文本域（TextareaState + soft_wrap + auto_grow，供 Feedback/TextExpander/Gesture 等复用）
    pub(in crate::views) fn get_or_create_textarea(
        &mut self,
        key: &str,
        placeholder: &str,
        min_rows: usize,
        max_rows: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextareaState> {
        let ph = i18n::tr_zh(placeholder);
        if let Some(existing) = self.textarea_inputs.get(key).cloned() {
            self.sync_cached_textarea_placeholder(key, &existing, ph, window, cx);
            return existing;
        }
        let min_r = min_rows.max(2);
        let max_r = max_rows.max(min_r + 2);
        let area = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(ph.clone())
                .soft_wrap(true)
                .auto_grow(min_r, max_r)
        });
        self.textarea_inputs.insert(key.to_string(), area.clone());
        self.textarea_placeholders.insert(key.to_string(), ph);
        area
    }

    /// 惰性创建双语多行文本域（使用 `i18n::t_or` 占位，适配战役 4 新增设置页多行配置零 i18n 门禁阻断）
    #[allow(clippy::too_many_arguments)]
    pub(in crate::views) fn get_or_create_textarea_bilingual(
        &mut self,
        key: &str,
        placeholder_zh: &str,
        placeholder_en: &str,
        min_rows: usize,
        max_rows: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextareaState> {
        let ph = i18n::t_or("", placeholder_zh, placeholder_en);
        if let Some(existing) = self.textarea_inputs.get(key).cloned() {
            self.sync_cached_textarea_placeholder(key, &existing, ph, window, cx);
            return existing;
        }
        let min_r = min_rows.max(2);
        let max_r = max_rows.max(min_r + 2);
        let area = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(ph.clone())
                .soft_wrap(true)
                .auto_grow(min_r, max_r)
        });
        self.textarea_inputs.insert(key.to_string(), area.clone());
        self.textarea_placeholders.insert(key.to_string(), ph);
        area
    }

    /// 惰性获取或创建设置项文本输入框（按 def.id 缓存 + 后端异步回包自动同步，彻底消除首帧空值/默认值冻结）
    pub(in crate::views) fn ensure_setting_input(
        &mut self,
        def: &'static SettingDef,
        cur_val: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let ph = if def.kind == ControlKind::PathPicker {
            i18n::t_or("", "输入或浏览文件夹路径...", "Enter or browse folder path...")
        } else if def.id == "cap-saveas-tmpl" {
            i18n::t_or("capture.saveAsTemplatePlaceholder", "留空则自动沿用自动保存规则（如 Tools3000_{datetime}）", "Leave blank to inherit auto-save rule (e.g. Tools3000_{datetime})")
        } else {
            i18n::t_or(def.label_key, def.fallback_zh, def.fallback_en)
        };
        if let Some(existing) = self.text_inputs.get(def.id).cloned() {
            self.sync_cached_input_placeholder(def.id, &existing, ph, window, cx);
            let prev_synced = self.text_input_last_backend.get(def.id).map(String::as_str).unwrap_or("");
            if prev_synced != cur_val {
                let ui_cur = existing.read(cx).value().to_string();
                // 仅当输入框尚未被用户手改（仍等于上次同步值）时，将最新异步后端值回刷进输入框
                if ui_cur == prev_synced {
                    let next_s = cur_val.to_string();
                    existing.update(cx, |st, cx| st.set_value(next_s, window, cx));
                }
                self.text_input_last_backend.insert(def.id.to_string(), cur_val.to_string());
            }
            return existing;
        }
        let lower_id = def.id.to_ascii_lowercase();
        let lower_fp = def.field_path.to_ascii_lowercase();
        let is_secret = (lower_id.contains("key") && lower_id.contains("api"))
            || lower_fp.contains("apikey") || lower_fp.contains("secret") || lower_fp.contains("password");
        let init_text = cur_val.to_string();
        let input = cx.new(|cx| {
            let mut st = InputState::new(window, cx).placeholder(ph.clone()).default_value(init_text.clone());
            if is_secret { st = st.masked(true); }
            st
        });
        self.text_input_placeholders.insert(def.id.to_string(), ph);
        let sub = cx.subscribe_in(&input, window, move |this, state, ev: &InputEvent, _, cx| {
            if Self::is_capture_filename_template_setting(def.id) && matches!(ev, InputEvent::Change) {
                let commit_val = state.read(cx).value().to_string();
                let seq = this.bump_capture_template_debounce_seq(def.id);
                cx.spawn(async move |weak, cx| {
                    cx.background_executor().timer(Duration::from_millis(280)).await;
                    let _ = weak.update(cx, |view, cx| {
                        if view.capture_template_debounce_seq(def.id) != seq { return; }
                        let existing = resolve_setting_display_string(&resolve_domain_value(&view.domains, def));
                        if existing != commit_val {
                            view.text_input_last_backend.insert(def.id.to_string(), commit_val.clone());
                            view.commit_setting(def, json!(commit_val), cx);
                        }
                    });
                }).detach();
                cx.notify();
                return;
            }
            if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                let next = state.read(cx).value().to_string();
                let existing = resolve_setting_display_string(&resolve_domain_value(&this.domains, def));
                if next != existing {
                    if Self::is_capture_filename_template_setting(def.id) {
                        this.bump_capture_template_debounce_seq(def.id);
                    }
                    this.text_input_last_backend.insert(def.id.to_string(), next.clone());
                    this.commit_setting(def, json!(next), cx);
                }
            }
        });
        self._subscriptions.push(sub);
        self.text_input_last_backend.insert(def.id.to_string(), cur_val.to_string());
        self.text_inputs.insert(def.id.to_string(), input.clone());
        input
    }
}
