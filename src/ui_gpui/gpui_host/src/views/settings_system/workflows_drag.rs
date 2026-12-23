// ─────────────────────────────────────────────────────────────────────────────
// settings_system/workflows_drag.rs — 动作流透明直框触发正交引擎、交互式录制器与 Alt-Drag 冲突化解
//
// 职责：
//   1. 正交「修饰键 + 鼠标键」解析/规范化/录制/16 语种格式化（与 C++ 后端 100% 同构）；
//   2. `windowkit.altDrag` 实时冲突仲裁与保证无二次冲突的替代触发推荐；
//   3. 排除应用进程名单 (`appBlacklist`) CSV 双向解析与格式化；
//   4. 动作流卡片级「设拖框」微晶录制槽、非阻断内联 5 键捕获感应条与冲突一键化解条；
//   5. 动作流编辑器透明直框触发配置块（含实时捕获感应区、9 项快捷组合、冲突条与排除进程输入框）。
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::component::input::InputState;
use gpui_kit::{AnyElement, Entity};

use super::workflows::{fallback_builtin_workflows, wf_localized_preset_meta, wf_tf};
use super::workflows_picker::BiText;
use super::*;
use crate::ui_primitives::micro_tag;

/// 修饰键 + 鼠标透明直框触发器配置项（对应 C++ `mouseDragTrigger`）
#[derive(Clone, Copy, Debug)]
pub(super) struct MouseDragTriggerOption {
    pub id: &'static str,
    pub title: BiText,
    pub recommended: bool,
}

/// 修饰键 + 鼠标透明直框快捷选项目录（含 Alt+左键、中键与全套经典推荐组合）
pub(super) const MOUSE_DRAG_TRIGGER_OPTIONS: &[MouseDragTriggerOption] = &[
    MouseDragTriggerOption {
        id: "",
        title: BiText::new("workflows.drag_opt_none", "未启用", "Disabled"),
        recommended: false,
    },
    MouseDragTriggerOption {
        id: "alt+left",
        title: BiText::new("workflows.drag_opt_alt_left", "Alt + 左键拖拽", "Alt + Left Drag"),
        recommended: false,
    },
    MouseDragTriggerOption {
        id: "alt+right",
        title: BiText::new("workflows.drag_opt_alt_right", "Alt + 右键拖拽（推荐）", "Alt + Right Drag (Recommended)"),
        recommended: true,
    },
    MouseDragTriggerOption {
        id: "ctrl+right",
        title: BiText::new("workflows.drag_opt_ctrl_right", "Ctrl + 右键拖拽", "Ctrl + Right Drag"),
        recommended: false,
    },
    MouseDragTriggerOption {
        id: "shift+right",
        title: BiText::new("workflows.drag_opt_shift_right", "Shift + 右键拖拽", "Shift + Right Drag"),
        recommended: false,
    },
    MouseDragTriggerOption {
        id: "ctrl+alt+left",
        title: BiText::new("workflows.drag_opt_ctrl_alt_left", "Ctrl + Alt + 左键拖拽", "Ctrl + Alt + Left Drag"),
        recommended: false,
    },
    MouseDragTriggerOption {
        id: "middle",
        title: BiText::new("workflows.drag_opt_middle", "中键拖拽", "Middle Drag"),
        recommended: false,
    },
    MouseDragTriggerOption {
        id: "x1",
        title: BiText::new("workflows.drag_opt_x1", "侧键 X1 拖拽", "Side Button X1 Drag"),
        recommended: false,
    },
    MouseDragTriggerOption {
        id: "x2",
        title: BiText::new("workflows.drag_opt_x2", "侧键 X2 拖拽", "Side Button X2 Drag"),
        recommended: false,
    },
];

/// 解析后的正交「修饰键 + 鼠标键」透明直框触发描述符（与 C++ 后端 100% 同构）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ParsedMouseDragTrigger {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub button: &'static str,
}

impl ParsedMouseDragTrigger {
    pub(super) fn to_canonical_string(self) -> String {
        let mut parts: Vec<&'static str> = Vec::with_capacity(4);
        if self.ctrl {
            parts.push("ctrl");
        }
        if self.alt {
            parts.push("alt");
        }
        if self.shift {
            parts.push("shift");
        }
        parts.push(self.button);
        parts.join("+")
    }
}

/// 将任意原始字符串解析为合法正交「修饰键 + 鼠标键」结构（铁律：`left`/`right` 至少需要 1 个修饰键）
pub(super) fn parse_mouse_drag_trigger(raw: &str) -> Option<ParsedMouseDragTrigger> {
    let compact: String = raw
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if compact.is_empty() || compact == "none" || compact == "off" {
        return None;
    }

    let mut ctrl = false;
    let mut alt = false;
    let mut shift = false;
    let mut button: Option<&'static str> = None;

    for tok in compact.split('+') {
        if tok.is_empty() {
            return None;
        }
        match tok {
            "ctrl" | "control" => ctrl = true,
            "alt" | "menu" => alt = true,
            "shift" => shift = true,
            "left" | "lbutton" | "mouseleft" | "mouse1" => {
                if button.is_some() {
                    return None;
                }
                button = Some("left");
            }
            "right" | "rbutton" | "mouseright" | "mouse2" => {
                if button.is_some() {
                    return None;
                }
                button = Some("right");
            }
            "middle" | "mbutton" | "mousemiddle" | "mouse3" => {
                if button.is_some() {
                    return None;
                }
                button = Some("middle");
            }
            "x1" | "mouse4" | "xbutton1" | "mousex1" => {
                if button.is_some() {
                    return None;
                }
                button = Some("x1");
            }
            "x2" | "mouse5" | "xbutton2" | "mousex2" => {
                if button.is_some() {
                    return None;
                }
                button = Some("x2");
            }
            _ => return None,
        }
    }

    let btn = button?;
    if matches!(btn, "left" | "right") && !ctrl && !alt && !shift {
        return None;
    }
    Some(ParsedMouseDragTrigger { ctrl, alt, shift, button: btn })
}

/// 规范化「修饰键 + 鼠标键」拖框触发串（输出 `[ctrl+][alt+][shift+]<left|right|middle|x1|x2>`）
pub(super) fn normalize_mouse_drag_trigger(raw: &str) -> String {
    parse_mouse_drag_trigger(raw)
        .map(ParsedMouseDragTrigger::to_canonical_string)
        .unwrap_or_default()
}

pub(super) fn find_mouse_drag_option(trigger_id: &str) -> Option<&'static MouseDragTriggerOption> {
    let key = normalize_mouse_drag_trigger(trigger_id);
    if key.is_empty() {
        return None;
    }
    MOUSE_DRAG_TRIGGER_OPTIONS
        .iter()
        .find(|opt| !opt.id.is_empty() && opt.id == key)
}

/// 将 GPUI 鼠标按下事件（按键 + 修饰键状态）实时录制转换为规范拖框触发串
pub(super) fn capture_mouse_drag_from_event(
    button: gpui_kit::MouseButton,
    modifiers: gpui_kit::Modifiers,
) -> Result<String, &'static str> {
    let btn = match button {
        gpui_kit::MouseButton::Left => "left",
        gpui_kit::MouseButton::Right => "right",
        gpui_kit::MouseButton::Middle => "middle",
        gpui_kit::MouseButton::Navigate(gpui_kit::NavigationDirection::Back) => "x1",
        gpui_kit::MouseButton::Navigate(gpui_kit::NavigationDirection::Forward) => "x2",
    };
    let has_mod = modifiers.control || modifiers.alt || modifiers.shift;
    if matches!(btn, "left" | "right") && !has_mod {
        return Err("modifier_required");
    }
    Ok(ParsedMouseDragTrigger {
        ctrl: modifiers.control,
        alt: modifiers.alt,
        shift: modifiers.shift,
        button: btn,
    }
    .to_canonical_string())
}

/// 将任意合法规范拖框触发串渲染为精准的 16 语种本地化可读标签（如 `Alt + 左键框选` / `Alt + Left Drag`）
pub(super) fn format_mouse_drag_trigger_label(trigger: &str) -> String {
    let Some(parsed) = parse_mouse_drag_trigger(trigger) else {
        return String::new();
    };
    let btn_label = match parsed.button {
        "left" => i18n::t_or_str("workflows.drag_btn_left", "左键框选", "Left Drag"),
        "right" => i18n::t_or_str("workflows.drag_btn_right", "右键框选", "Right Drag"),
        "middle" => i18n::t_or_str("workflows.drag_btn_middle", "中键框选", "Middle Drag"),
        "x1" => i18n::t_or_str("workflows.drag_btn_x1", "侧键 X1 框选", "Side X1 Drag"),
        "x2" => i18n::t_or_str("workflows.drag_btn_x2", "侧键 X2 框选", "Side X2 Drag"),
        _ => return String::new(),
    };
    let mut parts: Vec<String> = Vec::with_capacity(4);
    if parsed.ctrl {
        parts.push("Ctrl".to_string());
    }
    if parsed.alt {
        parts.push("Alt".to_string());
    }
    if parsed.shift {
        parts.push("Shift".to_string());
    }
    parts.push(btn_label);
    parts.join(" + ")
}

/// 窗口管理 Alt-Drag 冲突行为类型
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AltDragConflictAction {
    MoveWindow,
    ResizeWindow,
}

/// `windowkit.altDrag` 实时冲突检测结果（附带精准来源与保证无二次冲突的推荐替代组合）
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct AltDragConflictInfo {
    pub trigger: String,
    pub wm_modifier: String,
    pub action: AltDragConflictAction,
    pub source_label: String,
    pub suggested_trigger: &'static str,
}

fn fmt_tpl(tmpl: &str, args: &[(&str, &str)]) -> String {
    tools3000_settings_model::i18n::format_interpolated(tmpl, args, is_rtl())
}

/// 实时检测动作流透明直框触发器是否与「窗口管理 -> Alt 任意拖拽窗口」发生按键冲突
pub(super) fn detect_windowkit_alt_drag_conflict(
    trigger: &str,
    wm_domain: Option<&Value>,
) -> Option<AltDragConflictInfo> {
    let norm = normalize_mouse_drag_trigger(trigger);
    if norm.is_empty() {
        return None;
    }
    let wm = wm_domain?;
    let enabled = wm
        .pointer("/settings/features/altDrag")
        .or_else(|| wm.pointer("/features/altDrag"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !enabled {
        return None;
    }

    let raw_mod = wm
        .pointer("/settings/altDrag/modifier")
        .or_else(|| wm.pointer("/altDrag/modifier"))
        .and_then(Value::as_str)
        .unwrap_or("alt")
        .trim()
        .to_ascii_lowercase();
    let wm_modifier = if raw_mod == "ctrl_alt" || raw_mod == "ctrl+alt" {
        "ctrl_alt"
    } else {
        "alt"
    };
    let enable_move = wm
        .pointer("/settings/altDrag/enableMove")
        .or_else(|| wm.pointer("/altDrag/enableMove"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let enable_resize = wm
        .pointer("/settings/altDrag/enableResize")
        .or_else(|| wm.pointer("/altDrag/enableResize"))
        .and_then(Value::as_bool)
        .unwrap_or(true);

    let (action, suggested_trigger) = match (wm_modifier, norm.as_str()) {
        ("alt", "alt+left") if enable_move => (
            AltDragConflictAction::MoveWindow,
            if enable_resize { "ctrl+alt+left" } else { "alt+right" },
        ),
        ("alt", "alt+right") if enable_resize => (
            AltDragConflictAction::ResizeWindow,
            if enable_move { "ctrl+alt+left" } else { "alt+left" },
        ),
        ("ctrl_alt", "ctrl+alt+left") if enable_move => {
            (AltDragConflictAction::MoveWindow, "alt+right")
        }
        ("ctrl_alt", "ctrl+alt+right") if enable_resize => {
            (AltDragConflictAction::ResizeWindow, "alt+right")
        }
        _ => return None,
    };

    let mod_display = if wm_modifier == "ctrl_alt" { "Ctrl + Alt" } else { "Alt" };
    let source_tmpl = match action {
        AltDragConflictAction::MoveWindow => i18n::t_or_str(
            "workflows.drag_conflict_src_move",
            "窗口管理 -> {{mod}} 任意拖移窗口",
            "Window Manager -> {{mod}} Move Window",
        ),
        AltDragConflictAction::ResizeWindow => i18n::t_or_str(
            "workflows.drag_conflict_src_resize",
            "窗口管理 -> {{mod}} 右键缩放窗口",
            "Window Manager -> {{mod}} Resize Window",
        ),
    };
    let source_label = fmt_tpl(&source_tmpl, &[("mod", mod_display)]);

    Some(AltDragConflictInfo {
        trigger: norm,
        wm_modifier: wm_modifier.to_string(),
        action,
        source_label,
        suggested_trigger,
    })
}

/// 将单行排除应用进程文本（支持英文逗号/中文逗号/分号/换行）清洗并去重为标准进程名列表
pub(super) fn parse_app_blacklist_csv(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for seg in raw.split(|c: char| matches!(c, ',' | '，' | ';' | '；' | '\n' | '\r')) {
        let cleaned = seg.trim().to_ascii_lowercase();
        if cleaned.is_empty() {
            continue;
        }
        if !out.iter().any(|existing: &String| existing.eq_ignore_ascii_case(&cleaned)) {
            out.push(cleaned);
        }
    }
    out
}

/// 将排除应用进程列表格式化为单行逗号分隔字符串
pub(super) fn format_app_blacklist_csv(list: &[String]) -> String {
    list.iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

impl SettingsAppView {
    /// 首次进入动作流页且尚未缓存窗口管理域数据时，静默异步拉取一次以支撑实时 Alt-Drag 冲突检测
    pub(super) fn ensure_wm_domain_prefetched_for_workflows(&mut self, cx: &mut Context<Self>) {
        if is_ipc_connected()
            && !self.domains.contains_key("window_manager")
            && !self.ui_flags.get("wf_wm_prefetched").copied().unwrap_or(false)
        {
            self.ui_flags.insert("wf_wm_prefetched".into(), true);
            self.fetch_rpc_into("window_manager", "windowManager.getSettings", json!({}), cx);
        }
    }

    /// 载入拖框触发草稿与排除应用进程名单草稿
    pub(super) fn load_workflow_drag_draft(
        &mut self,
        wf: Option<&Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let drag_trigger = wf
            .and_then(|v| v.get("mouseDragTrigger"))
            .and_then(Value::as_str)
            .map(normalize_mouse_drag_trigger)
            .unwrap_or_default();
        let blacklist_csv = wf
            .and_then(|v| v.get("appBlacklist"))
            .and_then(Value::as_array)
            .map(|arr| {
                let items: Vec<String> = arr
                    .iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect();
                format_app_blacklist_csv(&items)
            })
            .unwrap_or_default();

        self.ui_strings.insert("wf_draft_mouse_drag".into(), drag_trigger);
        let bl_inp = self.get_or_create_wf_input(
            "wf-drag-blacklist",
            BiText::new(
                "workflows.drag_blacklist_placeholder",
                "输入进程名，逗号分隔（如 photoshop.exe, blender.exe, code.exe）",
                "Comma-separated process names (e.g. photoshop.exe, blender.exe, code.exe)",
            ),
            window,
            cx,
        );
        bl_inp.update(cx, |s, cx| s.set_value(blacklist_csv, window, cx));
    }

    pub(super) fn collect_workflow_drag_trigger(&self, input_source: &str) -> String {
        if input_source.trim() == "region_capture" {
            self.ui_strings
                .get("wf_draft_mouse_drag")
                .map(|s| normalize_mouse_drag_trigger(s))
                .unwrap_or_default()
        } else {
            String::new()
        }
    }

    pub(super) fn collect_workflow_app_blacklist(
        &self,
        input_source: &str,
        existing_wf: Option<&Value>,
        cx: &Context<Self>,
    ) -> Vec<String> {
        if input_source.trim() == "region_capture" {
            if let Some(inp) = self.text_inputs.get("wf-drag-blacklist") {
                return parse_app_blacklist_csv(&inp.read(cx).value());
            }
        }
        existing_wf
            .and_then(|v| v.get("appBlacklist"))
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// 停用「窗口管理 -> Alt 任意拖拽窗口」以一键化解拖框冲突（乐观更新 + 真实 RPC 持久化）
    pub(super) fn resolve_wm_disable_alt_drag(&mut self, cx: &mut Context<Self>) {
        let dom = self
            .domains
            .entry("window_manager".into())
            .or_insert_with(|| json!({}));
        tools3000_settings_model::write_dotted_value(dom, "settings.features.altDrag", json!(false));
        let msg = i18n::t_or_str(
            "workflows.drag_conflict_wm_disabled_toast",
            "已停用「窗口管理 -> Alt 任意拖拽窗口」，冲突已化解",
            "Disabled Window Manager Alt-Drag; conflict resolved",
        );
        if is_ipc_connected() {
            self.invoke_host_action_and_refresh(
                "windowManager.updateSettings",
                json!({ "settings": { "features": { "altDrag": false } } }),
                msg,
                "window_manager",
                cx,
            );
        } else {
            self.toast_text = Some((msg, false));
        }
        cx.notify();
    }

    /// 将「窗口管理 -> Alt 任意拖拽窗口」修饰键切换为 `Ctrl + Alt`，与 `Alt + 左键框选` 共存两不误
    pub(super) fn resolve_wm_switch_alt_drag_to_ctrl_alt(&mut self, cx: &mut Context<Self>) {
        let dom = self
            .domains
            .entry("window_manager".into())
            .or_insert_with(|| json!({}));
        tools3000_settings_model::write_dotted_value(
            dom,
            "settings.altDrag.modifier",
            json!("ctrl_alt"),
        );
        let msg = i18n::t_or_str(
            "workflows.drag_conflict_wm_switched_toast",
            "已将「窗口管理 -> 任意拖拽」切换为 Ctrl + Alt，现可与框选动作流共存",
            "Switched Window Manager drag modifier to Ctrl + Alt so both work together",
        );
        if is_ipc_connected() {
            self.invoke_host_action_and_refresh(
                "windowManager.updateSettings",
                json!({ "settings": { "altDrag": { "modifier": "ctrl_alt" } } }),
                msg,
                "window_manager",
                cx,
            );
        } else {
            self.toast_text = Some((msg, false));
        }
        cx.notify();
    }

    /// 统一应用动作流透明直框触发器（预设与自定义均走 `workflow.save`，自动接管同触发旧占用并乐观同步本地目录）
    pub(super) fn apply_workflow_mouse_drag_trigger(
        &mut self,
        wf: &Value,
        next_trigger: &str,
        cx: &mut Context<Self>,
    ) {
        let norm = normalize_mouse_drag_trigger(next_trigger);
        self.ui_strings.remove("wf_recording_drag_id");

        if self.workflows_catalog.is_empty() {
            self.workflows_catalog = fallback_builtin_workflows();
        }

        let target_id = wf.get("id").and_then(Value::as_str).unwrap_or("").to_string();
        let raw_name = wf.get("name").and_then(Value::as_str).unwrap_or("");
        let raw_desc = wf.get("description").and_then(Value::as_str).unwrap_or("");
        let (wf_display_name, _) = wf_localized_preset_meta(&target_id, raw_name, raw_desc);

        let mut taken_from_name: Option<String> = None;
        let mut cleared_old_payloads: Vec<Value> = Vec::new();
        if !norm.is_empty() {
            for item in &mut self.workflows_catalog {
                let item_id = item.get("id").and_then(Value::as_str).unwrap_or("");
                if item_id.is_empty() || item_id == target_id {
                    continue;
                }
                let cur_tr = item
                    .get("mouseDragTrigger")
                    .and_then(Value::as_str)
                    .map(normalize_mouse_drag_trigger)
                    .unwrap_or_default();
                if cur_tr == norm {
                    if taken_from_name.is_none() {
                        let old_raw_name = item.get("name").and_then(Value::as_str).unwrap_or("");
                        let old_raw_desc = item.get("description").and_then(Value::as_str).unwrap_or("");
                        let (old_loc, _) = wf_localized_preset_meta(item_id, old_raw_name, old_raw_desc);
                        taken_from_name = Some(old_loc);
                    }
                    if let Some(obj) = item.as_object_mut() {
                        obj.insert("mouseDragTrigger".into(), json!(""));
                    }
                    cleared_old_payloads.push(item.clone());
                }
            }
        }

        let mut patched = wf.clone();
        if let Some(obj) = patched.as_object_mut() {
            obj.insert("mouseDragTrigger".into(), json!(norm));
        }

        let mut updated_local = false;
        for item in &mut self.workflows_catalog {
            if item.get("id").and_then(Value::as_str) == Some(target_id.as_str()) {
                if let Some(obj) = item.as_object_mut() {
                    obj.insert("mouseDragTrigger".into(), json!(norm));
                }
                updated_local = true;
                break;
            }
        }
        if !updated_local && !target_id.is_empty() {
            self.workflows_catalog.push(patched.clone());
        }

        let trigger_label = format_mouse_drag_trigger_label(&norm);
        let toast_msg = if norm.is_empty() {
            wf_tf(
                "workflows.drag_cleared_toast",
                "已清空「{{name}}」的拖框触发",
                "Cleared drag trigger for \"{{name}}\"",
                &[("name", wf_display_name.as_str())],
            )
        } else if let Some(prev_name) = taken_from_name {
            wf_tf(
                "workflows.drag_saved_takeover_toast",
                "已将 {{trigger}} 设为「{{name}}」拖框触发（已从「{{prev}}」自动接管）",
                "Assigned {{trigger}} to \"{{name}}\" (automatically reassigned from \"{{prev}}\")",
                &[
                    ("trigger", trigger_label.as_str()),
                    ("name", wf_display_name.as_str()),
                    ("prev", prev_name.as_str()),
                ],
            )
        } else {
            wf_tf(
                "workflows.drag_saved_toast",
                "已将「{{name}}」拖框触发设为 {{trigger}}",
                "Set drag trigger for \"{{name}}\" to {{trigger}}",
                &[
                    ("name", wf_display_name.as_str()),
                    ("trigger", trigger_label.as_str()),
                ],
            )
        };

        if is_ipc_connected() {
            for old_wf in cleared_old_payloads {
                call_rpc_fire_and_forget("settings", "workflow.save", old_wf);
            }
            self.invoke_host_action_and_refresh(
                "workflow.save",
                patched,
                toast_msg,
                "workflows",
                cx,
            );
        } else {
            self.toast_text = Some((toast_msg, false));
        }
        cx.notify();
    }

    /// 渲染统一的 `windowkit.altDrag` 实时冲突警告与一键化解操作条（卡片级与编辑器级共享 SSOT）
    pub(super) fn render_drag_conflict_banner(
        &self,
        id_prefix: &str,
        conflict: &AltDragConflictInfo,
        on_use_alt: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let banner_tmpl = i18n::t_or_str(
            "workflows.drag_conflict_banner",
            "与「{{source}}」冲突，建议停用其中一项或切换组合键",
            "Conflicts with \"{{source}}\". Disable one or switch its modifier.",
        );
        let banner_text = fmt_tpl(&banner_tmpl, &[("source", conflict.source_label.as_str())]);
        let suggested_lbl = format_mouse_drag_trigger_label(conflict.suggested_trigger);
        let use_alt_tmpl = i18n::t_or_str(
            "workflows.drag_conflict_use_alt",
            "改用 {{trigger}}",
            "Use {{trigger}}",
        );
        let use_alt_btn_lbl = fmt_tpl(&use_alt_tmpl, &[("trigger", suggested_lbl.as_str())]);
        let can_switch_ctrl_alt = conflict.wm_modifier == "alt";

        h_dir()
            .w_full()
            .min_w_0()
            .px(px(11.0))
            .py(px(8.5))
            .rounded(px(R_CONTROL))
            .bg(pal.surface_elevated)
            .border_1()
            .border_color(pal.warning)
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap(px(8.0))
            .child(
                h_dir()
                    .flex_1()
                    .min_w(px(200.0))
                    .gap(px(7.0))
                    .items_center()
                    .child(
                        lucide_svg("circle-alert", 14.5)
                            .flex_shrink_0()
                            .text_color(pal.warning),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_primary)
                            .child(banner_text),
                    ),
            )
            .child(
                h_dir()
                    .flex_shrink_0()
                    .gap(px(6.0))
                    .items_center()
                    .flex_wrap()
                    .when(can_switch_ctrl_alt, |row| {
                        row.child(
                            std_button(
                                SharedString::from(format!("{id_prefix}-wm-ctrl-alt")),
                                i18n::t_or(
                                    "workflows.drag_conflict_switch_wm_ctrl_alt",
                                    "拖窗改用 Ctrl+Alt",
                                    "Use Ctrl+Alt for Window Drag",
                                ),
                                BTN_H_COMPACT,
                            )
                            .outline()
                            .flex_shrink_0()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.resolve_wm_switch_alt_drag_to_ctrl_alt(cx);
                            })),
                        )
                    })
                    .child(
                        std_button(
                            SharedString::from(format!("{id_prefix}-wm-disable")),
                            i18n::t_or(
                                "workflows.drag_conflict_disable_wm",
                                "停用窗口 Alt 拖拽",
                                "Disable Alt-Drag",
                            ),
                            BTN_H_COMPACT,
                        )
                        .outline()
                        .flex_shrink_0()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.resolve_wm_disable_alt_drag(cx);
                        })),
                    )
                    .child(
                        std_button(
                            SharedString::from(format!("{id_prefix}-use-alt")),
                            use_alt_btn_lbl,
                            BTN_H_COMPACT,
                        )
                        .ghost()
                        .flex_shrink_0()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            on_use_alt(this, window, cx);
                        })),
                    ),
            )
    }

    /// 渲染统一的交互式鼠标拖框实时捕获感应区（支持 Left/Right/Middle/X1/X2 + 全修饰键，裸左/右键友好拦截）
    pub(super) fn render_interactive_drag_capture_zone(
        &self,
        zone_id: impl Into<ElementId>,
        current_trigger: &str,
        on_captured: impl Fn(&mut Self, String, &mut Window, &mut Context<Self>) + Clone + 'static,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let cur_label = format_mouse_drag_trigger_label(current_trigger);
        let cur_badge = if !cur_label.is_empty() {
            let tmpl = i18n::t_or_str(
                "workflows.drag_recorder_current_prefix",
                "当前：{{trigger}}",
                "Current: {{trigger}}",
            );
            Some(fmt_tpl(&tmpl, &[("trigger", cur_label.as_str())]))
        } else {
            None
        };
        let prompt = i18n::t_or(
            "workflows.drag_recorder_prompt",
            "按住修饰键 + 点击鼠标键即可录制（如 Alt + 左键），中键 / 侧键可直接点按",
            "Hold a modifier + click a mouse button to record (e.g. Alt + Left), or click Middle / Side directly",
        );

        let cb_rc: std::rc::Rc<dyn Fn(&mut Self, String, &mut Window, &mut Context<Self>)> =
            std::rc::Rc::new(on_captured);

        let mut zone = h_dir()
            .id(zone_id)
            .w_full()
            .min_w_0()
            .px(px(12.0))
            .py(px(10.0))
            .rounded(px(R_CONTROL))
            .cursor_pointer()
            .bg(pal.accent_soft)
            .border_1()
            .border_color(pal.accent)
            .hover(move |s| s.bg(pal.wash_strong))
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap(px(8.0));

        for btn in [
            gpui_kit::MouseButton::Left,
            gpui_kit::MouseButton::Right,
            gpui_kit::MouseButton::Middle,
            gpui_kit::MouseButton::Navigate(gpui_kit::NavigationDirection::Back),
            gpui_kit::MouseButton::Navigate(gpui_kit::NavigationDirection::Forward),
        ] {
            let cb = cb_rc.clone();
            zone = zone.on_mouse_down(
                btn,
                cx.listener(move |this, ev: &gpui_kit::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    match capture_mouse_drag_from_event(btn, ev.modifiers) {
                        Ok(trigger) => {
                            cb(this, trigger, window, cx);
                        }
                        Err(_) => {
                            this.toast_text = Some((
                                i18n::t_or_str(
                                    "workflows.drag_err_modifier_required",
                                    "左键/右键拖框需同时按住 Alt、Ctrl 或 Shift 修饰键，以免影响正常点击",
                                    "Left/Right drag requires holding Alt, Ctrl, or Shift so normal clicks are unaffected",
                                ),
                                true,
                            ));
                            cx.notify();
                        }
                    }
                }),
            );
        }

        zone.child(
            h_dir()
                .flex_1()
                .min_w(px(200.0))
                .gap(px(8.0))
                .items_center()
                .child(
                    lucide_svg("crosshair", 15.0)
                        .flex_shrink_0()
                        .text_color(pal.accent_text),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_start_dir()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.accent_text)
                        .child(prompt),
                ),
        )
        .when_some(cur_badge, |row, badge| row.child(micro_tag(badge, true, pal)))
    }

    /// 渲染动作流编辑器「4. 修饰键 + 鼠标透明直框触发」配置块（含交互录制、快捷芯片、冲突化解与排除进程名单）
    pub(super) fn render_wf_drag_trigger_box(
        &self,
        draft_mouse_drag: &str,
        blacklist_inp: &Entity<InputState>,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let norm_drag = normalize_mouse_drag_trigger(draft_mouse_drag);
        let heading = i18n::t_or(
            "workflows.drag_trigger_heading",
            "4. 修饰键 + 鼠标透明直框触发（无暗罩闪动）",
            "4. Modifier + Transparent Mouse Drag Trigger (No Dim Overlay)",
        );
        let tag = i18n::t_or(
            "workflows.drag_trigger_tag",
            "免切全屏暗罩 · 松手即执行",
            "No Dim Flash · Runs on Release",
        );
        let desc = i18n::t_or(
            "workflows.drag_trigger_desc",
            "按住组合键并拖拽鼠标即可在桌面直接拉出透明选框，松开鼠标瞬间执行本动作流",
            "Hold the selected trigger and drag directly on screen to draw a transparent box; releases straight into this workflow",
        );
        let conflict =
            detect_windowkit_alt_drag_conflict(&norm_drag, self.domains.get("window_manager"));
        let capture_zone = self.render_interactive_drag_capture_zone(
            "wf-editor-drag-capture",
            &norm_drag,
            |this, captured, _, cx| {
                let lbl = format_mouse_drag_trigger_label(&captured);
                this.ui_strings.insert("wf_draft_mouse_drag".into(), captured);
                let tmpl = i18n::t_or_str(
                    "workflows.drag_editor_captured_toast",
                    "已录制草稿拖框触发：{{trigger}}",
                    "Recorded draft drag trigger: {{trigger}}",
                );
                this.toast_text = Some((fmt_tpl(&tmpl, &[("trigger", lbl.as_str())]), false));
                cx.notify();
            },
            pal,
            cx,
        );
        let conflict_el = conflict.as_ref().map(|info| {
            let suggested = info.suggested_trigger;
            self.render_drag_conflict_banner(
                "wf-editor-drag-conflict",
                info,
                move |this, _, cx| {
                    this.ui_strings
                        .insert("wf_draft_mouse_drag".into(), suggested.to_string());
                    cx.notify();
                },
                pal,
                cx,
            )
        });
        let custom_non_preset = !norm_drag.is_empty() && find_mouse_drag_option(&norm_drag).is_none();
        let custom_label = if custom_non_preset {
            format_mouse_drag_trigger_label(&norm_drag)
        } else {
            String::new()
        };

        v_flex()
            .w_full()
            .p(px(11.0))
            .rounded(px(R_CONTROL))
            .bg(pal.surface_elevated)
            .border_1()
            .border_color(if conflict.is_some() {
                pal.warning
            } else if !norm_drag.is_empty() {
                pal.accent_border
            } else {
                pal.border_hairline
            })
            .gap(px(9.0))
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(6.0))
                    .child(
                        h_dir()
                            .gap(px(6.0))
                            .items_center()
                            .child(lucide_svg("crosshair", 14.0).text_color(pal.accent_text))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(heading),
                            ),
                    )
                    .child(micro_tag(tag, !norm_drag.is_empty(), pal)),
            )
            .child(
                div()
                    .w_full()
                    .text_start_dir()
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_muted)
                    .child(desc),
            )
            .child(
                v_flex()
                    .w_full()
                    .gap(px(5.0))
                    .child(
                        h_dir()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::t_or(
                                        "workflows.drag_editor_capture_title",
                                        "交互录制感应区",
                                        "Interactive Recorder",
                                    )),
                            )
                            .when(custom_non_preset, |r| {
                                r.child(micro_tag(custom_label.clone(), true, pal))
                            }),
                    )
                    .child(capture_zone),
            )
            .child(
                h_dir()
                    .w_full()
                    .gap(px(5.5))
                    .flex_wrap()
                    .items_center()
                    .children(MOUSE_DRAG_TRIGGER_OPTIONS.iter().map(|opt| {
                        let opt_id = opt.id;
                        let active = norm_drag == opt_id;
                        let v_s = opt_id.to_string();
                        let chip_id = if opt_id.is_empty() {
                            "wf-drag-none".to_string()
                        } else {
                            format!("wf-drag-{}", opt_id.replace('+', "-"))
                        };
                        selectable_chip(SharedString::from(chip_id), opt.title.resolve(), active, pal)
                            .when(opt.recommended && !active, |chip| {
                                chip.border_color(pal.accent_border)
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.ui_strings.insert("wf_draft_mouse_drag".into(), v_s.clone());
                                cx.notify();
                            }))
                    })),
            )
            .when_some(conflict_el, |col, el| col.child(el))
            .when(!norm_drag.is_empty(), |col| {
                col.child(
                    v_flex()
                        .w_full()
                        .pt(px(8.0))
                        .border_t_1()
                        .border_color(pal.border_hairline)
                        .gap(px(5.0))
                        .child(
                            h_dir()
                                .w_full()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_secondary)
                                        .child(i18n::t_or(
                                            "workflows.drag_blacklist_label",
                                            "排除应用进程（选填）",
                                            "Excluded Processes (Optional)",
                                        )),
                                )
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(i18n::t_or(
                                            "workflows.drag_blacklist_hint",
                                            "在这些设计、3D 或 IDE 软件中自动放行鼠标组合键，不拦截拖拽",
                                            "Pass mouse drag combinations through untouched in these design, 3D, or IDE apps",
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .font_family(cached_mono_font_family())
                                .child(t3k_input(blacklist_inp, BTN_H_STANDARD).cleanable(true)),
                        ),
                )
            })
    }

    /// 渲染动作流卡片右侧微晶「设拖框」录制槽 + 一键清空按钮（与 `hotkey_recorder_slot` 同风格）
    pub(super) fn render_card_drag_trigger_slot(
        &self,
        idx: usize,
        wf: &Value,
        wf_id: &str,
        mouse_drag_trigger: &str,
        drag_label: &str,
        is_drag_recording: bool,
        has_drag_conflict: bool,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let drag_tip = i18n::t_or(
            "workflows.drag_slot_tooltip",
            "点击录制或快速切换透明直框鼠标触发（按住 Alt/Ctrl/Shift + 鼠标键）",
            "Click to record or pick a transparent drag trigger (hold Alt/Ctrl/Shift + mouse button)",
        );
        let id_rec_toggle = wf_id.to_string();
        let has_drag = !mouse_drag_trigger.is_empty();
        let drag_lbl_slot = drag_label.to_string();
        let wf_for_drag_clr = wf.clone();

        h_dir()
            .gap(px(4.0))
            .items_center()
            .child(
                div()
                    .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(
                        hotkey_recorder_slot(
                            SharedString::from(format!("wf-row-drag-{idx}")),
                            is_drag_recording,
                            false,
                            pal,
                        )
                        .when(has_drag_conflict && !is_drag_recording, |slot| {
                            slot.border_color(pal.warning)
                        })
                        .tooltip(move |w, cx| Tooltip::new(drag_tip.clone()).build(w, cx))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if is_drag_recording {
                                this.ui_strings.remove("wf_recording_drag_id");
                            } else {
                                if this.recording_hotkey.is_some()
                                    || this.inline_hotkey_target.is_some()
                                {
                                    this.cancel_hotkey_recording(cx);
                                }
                                this.ui_strings
                                    .insert("wf_recording_drag_id".into(), id_rec_toggle.clone());
                            }
                            cx.notify();
                        }))
                        .child(if is_drag_recording {
                            h_dir()
                                .px(px(4.0))
                                .gap(px(5.0))
                                .items_center()
                                .child(
                                    lucide_svg("crosshair", 12.5)
                                        .flex_shrink_0()
                                        .text_color(pal.accent_text),
                                )
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.accent_text)
                                        .whitespace_nowrap()
                                        .child(i18n::t_or(
                                            "workflows.drag_slot_recording",
                                            "请点击组合键...",
                                            "Click with mod...",
                                        )),
                                )
                                .into_any_element()
                        } else if !has_drag {
                            h_dir()
                                .px(px(4.0))
                                .gap(px(4.5))
                                .items_center()
                                .child(
                                    lucide_svg("crosshair", 12.5)
                                        .flex_shrink_0()
                                        .text_color(pal.text_muted),
                                )
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .whitespace_nowrap()
                                        .child(i18n::t_or(
                                            "workflows.set_drag_compact",
                                            "设拖框",
                                            "Set Drag",
                                        )),
                                )
                                .into_any_element()
                        } else {
                            h_dir()
                                .px(px(4.5))
                                .gap(px(5.0))
                                .items_center()
                                .child(
                                    lucide_svg("crosshair", 12.5)
                                        .flex_shrink_0()
                                        .text_color(if has_drag_conflict {
                                            pal.warning
                                        } else {
                                            pal.accent_text
                                        }),
                                )
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if has_drag_conflict {
                                            pal.warning
                                        } else {
                                            pal.text_primary
                                        })
                                        .whitespace_nowrap()
                                        .child(drag_lbl_slot),
                                )
                                .when(has_drag_conflict, |r| {
                                    r.child(
                                        lucide_svg("circle-alert", 12.0)
                                            .flex_shrink_0()
                                            .text_color(pal.warning),
                                    )
                                })
                                .into_any_element()
                        }),
                    ),
            )
            .when(has_drag, |drag_row| {
                drag_row.child(
                    sys_flat_trash_button(
                        SharedString::from(format!("wf-row-drag-clr-{idx}")),
                        i18n::t_or(
                            "workflows.clear_drag_trigger_tip",
                            "清空透明直框触发",
                            "Clear drag trigger",
                        ),
                        pal,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.apply_workflow_mouse_drag_trigger(&wf_for_drag_clr, "", cx);
                    })),
                )
            })
    }

    /// 渲染卡片下方非阻断展开的「交互式录制与快选条」
    pub(super) fn render_card_drag_recorder_panel(
        &self,
        idx: usize,
        wf: &Value,
        mouse_drag_trigger: &str,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const CARD_QUICK_DRAG_PRESETS: &[&str] =
            &["alt+left", "alt+right", "ctrl+alt+left", "middle", "x1", "x2"];
        let wf_capture = wf.clone();
        let wf_clr_btn = wf.clone();
        let capture_zone = self.render_interactive_drag_capture_zone(
            SharedString::from(format!("wf-card-drag-cap-{idx}")),
            mouse_drag_trigger,
            move |this, captured, _, cx| {
                this.apply_workflow_mouse_drag_trigger(&wf_capture, &captured, cx);
            },
            pal,
            cx,
        );

        v_flex()
            .w_full()
            .min_w_0()
            .p(px(11.0))
            .rounded(px(R_CONTROL))
            .bg(pal.surface_elevated)
            .border_1()
            .border_color(pal.accent_border)
            .gap(px(8.5))
            .child(capture_zone)
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .gap(px(5.5))
                            .flex_wrap()
                            .items_center()
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or(
                                        "workflows.drag_recorder_presets_label",
                                        "常用快捷组合",
                                        "Quick Presets",
                                    )),
                            )
                            .children(CARD_QUICK_DRAG_PRESETS.iter().map(|&spec| {
                                let active = mouse_drag_trigger == spec;
                                let lbl = format_mouse_drag_trigger_label(spec);
                                let wf_pick = wf.clone();
                                selectable_chip(
                                    SharedString::from(format!(
                                        "wf-card-drag-q-{idx}-{}",
                                        spec.replace('+', "-")
                                    )),
                                    lbl,
                                    active,
                                    pal,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.apply_workflow_mouse_drag_trigger(&wf_pick, spec, cx);
                                }))
                            })),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(5.0))
                            .items_center()
                            .when(!mouse_drag_trigger.is_empty(), |r| {
                                r.child(
                                    std_button(
                                        SharedString::from(format!("wf-card-drag-rec-clr-{idx}")),
                                        i18n::t_or(
                                            "workflows.drag_recorder_clear_btn",
                                            "清空",
                                            "Clear",
                                        ),
                                        BTN_H_COMPACT,
                                    )
                                    .ghost()
                                    .icon(t3k_btn_icon("trash-2"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.apply_workflow_mouse_drag_trigger(&wf_clr_btn, "", cx);
                                    })),
                                )
                            })
                            .child(
                                std_button(
                                    SharedString::from(format!("wf-card-drag-rec-cancel-{idx}")),
                                    i18n::t_or(
                                        "workflows.drag_recorder_cancel_btn",
                                        "取消",
                                        "Cancel",
                                    ),
                                    BTN_H_COMPACT,
                                )
                                .ghost()
                                .icon(t3k_btn_icon("x"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ui_strings.remove("wf_recording_drag_id");
                                    cx.notify();
                                })),
                            ),
                    ),
            )
            .child(
                h_dir()
                    .w_full()
                    .gap(px(5.5))
                    .items_center()
                    .child(
                        lucide_svg("info", 12.5)
                            .flex_shrink_0()
                            .text_color(pal.text_muted),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(i18n::t_or(
                                "workflows.drag_recorder_tap_hint",
                                "轻点不误触：12px 内原样透传单击，拖拽超过 12px 才出透明选框，松手即出结果",
                                "Click-safe: clicks under 12px pass through untouched; dragging past 12px draws a transparent box and runs on release",
                            )),
                    ),
            )
            .into_any_element()
    }

    /// 渲染动作流卡片底部实时 `windowkit.altDrag` 冲突警告与一键化解条
    pub(super) fn render_card_drag_conflict_bar(
        &self,
        idx: usize,
        wf: &Value,
        conflict: &AltDragConflictInfo,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let suggested = conflict.suggested_trigger;
        let wf_alt = wf.clone();
        self.render_drag_conflict_banner(
            &format!("wf-card-drag-conflict-{idx}"),
            conflict,
            move |this, _, cx| {
                this.apply_workflow_mouse_drag_trigger(&wf_alt, suggested, cx);
            },
            pal,
            cx,
        )
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets_icons::{t3k_icon_path, Tools3000Assets};
    use gpui_kit::AssetSource;

    #[test]
    fn normalize_mouse_drag_trigger_supports_full_orthogonal_matrix_and_guardrails() {
        assert_eq!(normalize_mouse_drag_trigger("alt+left"), "alt+left");
        assert_eq!(normalize_mouse_drag_trigger("  ALT + LButton "), "alt+left");
        assert_eq!(normalize_mouse_drag_trigger("shift+alt+ctrl+left"), "ctrl+alt+shift+left");
        assert_eq!(normalize_mouse_drag_trigger("alt+ctrl+mouse1"), "ctrl+alt+left");
        assert_eq!(normalize_mouse_drag_trigger("Ctrl+Right"), "ctrl+right");
        assert_eq!(normalize_mouse_drag_trigger("menu+rbutton"), "alt+right");
        assert_eq!(normalize_mouse_drag_trigger("shift+alt+right"), "alt+shift+right");
        assert_eq!(normalize_mouse_drag_trigger("middle"), "middle");
        assert_eq!(normalize_mouse_drag_trigger("MButton"), "middle");
        assert_eq!(normalize_mouse_drag_trigger("alt+middle"), "alt+middle");
        assert_eq!(normalize_mouse_drag_trigger("ctrl+shift+mouse3"), "ctrl+shift+middle");
        assert_eq!(normalize_mouse_drag_trigger("x1"), "x1");
        assert_eq!(normalize_mouse_drag_trigger("Mouse4"), "x1");
        assert_eq!(normalize_mouse_drag_trigger("alt+xbutton1"), "alt+x1");
        assert_eq!(normalize_mouse_drag_trigger("x2"), "x2");
        assert_eq!(normalize_mouse_drag_trigger("ctrl+mouse5"), "ctrl+x2");
        // 铁律护栏：裸左键/裸右键、空串、关闭值、未知键或双鼠键均拒收
        assert_eq!(normalize_mouse_drag_trigger(""), "");
        assert_eq!(normalize_mouse_drag_trigger("none"), "");
        assert_eq!(normalize_mouse_drag_trigger("off"), "");
        assert_eq!(normalize_mouse_drag_trigger("left"), "");
        assert_eq!(normalize_mouse_drag_trigger("lbutton"), "");
        assert_eq!(normalize_mouse_drag_trigger("right"), "");
        assert_eq!(normalize_mouse_drag_trigger("rbutton"), "");
        assert_eq!(normalize_mouse_drag_trigger("alt"), "");
        assert_eq!(normalize_mouse_drag_trigger("alt+left+right"), "");
        assert_eq!(normalize_mouse_drag_trigger("alt+unknown"), "");
        assert_eq!(normalize_mouse_drag_trigger("alt++left"), "");
    }

    #[test]
    fn capture_mouse_drag_from_event_maps_buttons_modifiers_and_blocks_bare_left_right() {
        let bare = gpui_kit::Modifiers::default();
        assert_eq!(
            capture_mouse_drag_from_event(gpui_kit::MouseButton::Left, bare),
            Err("modifier_required")
        );
        assert_eq!(
            capture_mouse_drag_from_event(gpui_kit::MouseButton::Right, bare),
            Err("modifier_required")
        );
        assert_eq!(
            capture_mouse_drag_from_event(gpui_kit::MouseButton::Middle, bare),
            Ok("middle".to_string())
        );
        assert_eq!(
            capture_mouse_drag_from_event(
                gpui_kit::MouseButton::Navigate(gpui_kit::NavigationDirection::Back),
                bare
            ),
            Ok("x1".to_string())
        );
        assert_eq!(
            capture_mouse_drag_from_event(
                gpui_kit::MouseButton::Navigate(gpui_kit::NavigationDirection::Forward),
                bare
            ),
            Ok("x2".to_string())
        );

        let alt_mod = gpui_kit::Modifiers { alt: true, ..Default::default() };
        assert_eq!(
            capture_mouse_drag_from_event(gpui_kit::MouseButton::Left, alt_mod),
            Ok("alt+left".to_string())
        );
        assert_eq!(
            capture_mouse_drag_from_event(gpui_kit::MouseButton::Right, alt_mod),
            Ok("alt+right".to_string())
        );

        let ctrl_alt_shift = gpui_kit::Modifiers {
            control: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert_eq!(
            capture_mouse_drag_from_event(gpui_kit::MouseButton::Left, ctrl_alt_shift),
            Ok("ctrl+alt+shift+left".to_string())
        );
        assert_eq!(
            capture_mouse_drag_from_event(gpui_kit::MouseButton::Middle, ctrl_alt_shift),
            Ok("ctrl+alt+shift+middle".to_string())
        );
        assert_eq!(
            capture_mouse_drag_from_event(
                gpui_kit::MouseButton::Navigate(gpui_kit::NavigationDirection::Back),
                alt_mod
            ),
            Ok("alt+x1".to_string())
        );
    }

    #[test]
    fn format_mouse_drag_trigger_label_renders_all_combinations_and_quick_options() {
        assert_eq!(format_mouse_drag_trigger_label(""), "");
        assert_eq!(format_mouse_drag_trigger_label("left"), "");
        assert_eq!(format_mouse_drag_trigger_label("right"), "");

        for spec in [
            "alt+left",
            "ctrl+left",
            "shift+left",
            "alt+shift+left",
            "ctrl+alt+left",
            "alt+right",
            "middle",
            "alt+middle",
            "x1",
            "ctrl+x1",
            "x2",
        ] {
            let lbl = format_mouse_drag_trigger_label(spec);
            assert!(!lbl.is_empty(), "Expected non-empty label for `{spec}`");
            if spec.contains("ctrl+") {
                assert!(lbl.contains("Ctrl"), "Missing Ctrl in `{lbl}`");
            }
            if spec.contains("alt+") {
                assert!(lbl.contains("Alt"), "Missing Alt in `{lbl}`");
            }
            if spec.contains("shift+") {
                assert!(lbl.contains("Shift"), "Missing Shift in `{lbl}`");
            }
        }

        assert!(MOUSE_DRAG_TRIGGER_OPTIONS.iter().any(|o| o.id == "alt+left"));
        assert!(MOUSE_DRAG_TRIGGER_OPTIONS.iter().any(|o| o.id == "middle"));
        assert!(MOUSE_DRAG_TRIGGER_OPTIONS.iter().any(|o| o.id == "alt+right"));
        assert!(MOUSE_DRAG_TRIGGER_OPTIONS.iter().any(|o| o.id == "ctrl+alt+left"));
        for opt in MOUSE_DRAG_TRIGGER_OPTIONS {
            if !opt.id.is_empty() {
                assert_eq!(normalize_mouse_drag_trigger(opt.id), opt.id);
                assert!(find_mouse_drag_option(opt.id).is_some());
            }
        }
    }

    #[test]
    fn detect_windowkit_alt_drag_conflict_handles_all_modifiers_flags_and_safe_suggestions() {
        assert_eq!(detect_windowkit_alt_drag_conflict("alt+left", None), None);
        let disabled_wm = json!({
            "settings": {
                "features": { "altDrag": false },
                "altDrag": { "modifier": "alt", "enableMove": true, "enableResize": true }
            }
        });
        assert_eq!(detect_windowkit_alt_drag_conflict("alt+left", Some(&disabled_wm)), None);

        let wm_alt_both = json!({
            "settings": {
                "features": { "altDrag": true },
                "altDrag": { "modifier": "alt", "enableMove": true, "enableResize": true }
            }
        });
        let c_move = detect_windowkit_alt_drag_conflict("ALT + Left", Some(&wm_alt_both))
            .expect("alt+left must conflict with alt move");
        assert_eq!(c_move.trigger, "alt+left");
        assert_eq!(c_move.wm_modifier, "alt");
        assert_eq!(c_move.action, AltDragConflictAction::MoveWindow);
        assert_eq!(
            detect_windowkit_alt_drag_conflict(c_move.suggested_trigger, Some(&wm_alt_both)),
            None
        );

        let c_resize = detect_windowkit_alt_drag_conflict("alt+right", Some(&wm_alt_both))
            .expect("alt+right must conflict with alt resize");
        assert_eq!(c_resize.action, AltDragConflictAction::ResizeWindow);
        assert_eq!(
            detect_windowkit_alt_drag_conflict(c_resize.suggested_trigger, Some(&wm_alt_both)),
            None
        );

        assert_eq!(detect_windowkit_alt_drag_conflict("ctrl+alt+left", Some(&wm_alt_both)), None);
        assert_eq!(detect_windowkit_alt_drag_conflict("middle", Some(&wm_alt_both)), None);
        assert_eq!(detect_windowkit_alt_drag_conflict("x1", Some(&wm_alt_both)), None);

        let wm_alt_move_only = json!({
            "features": { "altDrag": true },
            "altDrag": { "modifier": "alt", "enableMove": true, "enableResize": false }
        });
        let c_move_only = detect_windowkit_alt_drag_conflict("alt+left", Some(&wm_alt_move_only))
            .expect("flat WM structure must be supported");
        assert_eq!(c_move_only.suggested_trigger, "alt+right");
        assert_eq!(detect_windowkit_alt_drag_conflict("alt+right", Some(&wm_alt_move_only)), None);

        let wm_alt_resize_only = json!({
            "settings": {
                "features": { "altDrag": true },
                "altDrag": { "modifier": "alt", "enableMove": false, "enableResize": true }
            }
        });
        assert_eq!(detect_windowkit_alt_drag_conflict("alt+left", Some(&wm_alt_resize_only)), None);
        let c_res_only = detect_windowkit_alt_drag_conflict("alt+right", Some(&wm_alt_resize_only))
            .expect("alt+right conflicts with resize-only");
        assert_eq!(c_res_only.suggested_trigger, "alt+left");

        let wm_ctrl_alt = json!({
            "settings": {
                "features": { "altDrag": true },
                "altDrag": { "modifier": "ctrl_alt", "enableMove": true, "enableResize": true }
            }
        });
        assert_eq!(detect_windowkit_alt_drag_conflict("alt+left", Some(&wm_ctrl_alt)), None);
        assert_eq!(detect_windowkit_alt_drag_conflict("alt+right", Some(&wm_ctrl_alt)), None);
        let c_ca_left = detect_windowkit_alt_drag_conflict("ctrl+alt+left", Some(&wm_ctrl_alt))
            .expect("ctrl+alt+left conflicts with ctrl_alt move");
        assert_eq!(c_ca_left.wm_modifier, "ctrl_alt");
        assert_eq!(c_ca_left.suggested_trigger, "alt+right");
        assert_eq!(
            detect_windowkit_alt_drag_conflict(c_ca_left.suggested_trigger, Some(&wm_ctrl_alt)),
            None
        );
        let c_ca_right = detect_windowkit_alt_drag_conflict("ctrl+alt+right", Some(&wm_ctrl_alt))
            .expect("ctrl+alt+right conflicts with ctrl_alt resize");
        assert_eq!(c_ca_right.action, AltDragConflictAction::ResizeWindow);
        assert_eq!(
            detect_windowkit_alt_drag_conflict(c_ca_right.suggested_trigger, Some(&wm_ctrl_alt)),
            None
        );
    }

    #[test]
    fn app_blacklist_csv_roundtrip_dedupes_and_normalizes() {
        let parsed =
            parse_app_blacklist_csv("Photoshop.exe, blender.exe，CODE.EXE; photoshop.exe\nfigma.exe ");
        assert_eq!(
            parsed,
            vec!["photoshop.exe", "blender.exe", "code.exe", "figma.exe"]
        );
        assert_eq!(
            format_app_blacklist_csv(&parsed),
            "photoshop.exe, blender.exe, code.exe, figma.exe"
        );
        assert!(parse_app_blacklist_csv(" , ; \n ").is_empty());
    }

    #[test]
    fn drag_recorder_and_conflict_icons_are_statically_embedded() {
        for ico in ["crosshair", "circle-alert", "info", "trash-2", "x", "check", "sparkles"] {
            let p = t3k_icon_path(ico);
            assert!(
                Tools3000Assets.load(p.as_ref()).expect("load ok").is_some(),
                "Missing embedded drag-recorder icon `{ico}`"
            );
        }
    }
}
