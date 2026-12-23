// ─────────────────────────────────────────────────────────────────────────────
// settings_system/workflows_modal.rs — Issue #462 动作流可拖动居中浮层弹窗
//
// 职责：
//   1. 提供独立于主滚动区的可拖动居中浮层弹窗，保留底层动作流列表当前滚动位置；
//   2. 顶栏支持左键拖动（视口安全夹紧，绝不拖出可视区域）与双击一键回中；
//   3. 100% 复用既有 `render_workflow_category_selector` 与 `render_workflow_composer_body`，
//      状态存储复用 `SettingsAppView.ui_strings` / `ui_flags`，零冗余结构字段。
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::{
    AnyElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
};

use super::workflows::workflow_token_zh;
use super::*;
use crate::ui_primitives::{floating_shadows, R_OVERLAY};

const WF_MODAL_MAX_WIDTH: f32 = 820.0;
const WF_MODAL_WIDTH_RATIO: f32 = 0.92;
const WF_MODAL_HEIGHT_RATIO: f32 = 0.84;
const WF_MODAL_EDGE_MARGIN: f32 = 12.0;

const WF_MODAL_KEY_OFFSET_X: &str = "wf_modal_offset_x";
const WF_MODAL_KEY_OFFSET_Y: &str = "wf_modal_offset_y";
const WF_MODAL_KEY_DRAG_ORIGIN: &str = "wf_modal_drag_origin";

/// 根据当前视口尺寸计算动作流编辑器弹窗的宽度 `min(92vw, 820px)` 与最大高度 `84vh`
pub(crate) fn compute_workflow_modal_size(viewport_w: f32, viewport_h: f32) -> (f32, f32) {
    if !viewport_w.is_finite()
        || !viewport_h.is_finite()
        || viewport_w <= 0.0
        || viewport_h <= 0.0
    {
        return (320.0, 320.0);
    }
    let safe_w = (viewport_w - WF_MODAL_EDGE_MARGIN * 2.0)
        .max(320.0)
        .min(viewport_w);
    let safe_h = (viewport_h - WF_MODAL_EDGE_MARGIN * 2.0)
        .max(320.0)
        .min(viewport_h);
    let modal_w = (viewport_w * WF_MODAL_WIDTH_RATIO)
        .min(WF_MODAL_MAX_WIDTH)
        .min(safe_w);
    let modal_max_h = (viewport_h * WF_MODAL_HEIGHT_RATIO).min(safe_h);
    (modal_w, modal_max_h)
}

/// 将弹窗拖动偏移量严格夹紧在可视区域内，防止拖出屏幕找不回来；对负尺寸/非有限值安全归零
pub(crate) fn clamp_workflow_modal_offset(
    dx: f32,
    dy: f32,
    viewport_w: f32,
    viewport_h: f32,
    modal_w: f32,
    modal_h: f32,
) -> (f32, f32) {
    if !viewport_w.is_finite()
        || !viewport_h.is_finite()
        || !modal_w.is_finite()
        || !modal_h.is_finite()
        || viewport_w <= 0.0
        || viewport_h <= 0.0
        || modal_w <= 0.0
        || modal_h <= 0.0
    {
        return (0.0, 0.0);
    }
    let safe_dx = if dx.is_finite() { dx } else { 0.0 };
    let safe_dy = if dy.is_finite() { dy } else { 0.0 };
    let max_dx = ((viewport_w - modal_w) * 0.5 - WF_MODAL_EDGE_MARGIN).max(0.0);
    let max_dy = ((viewport_h - modal_h) * 0.5 - WF_MODAL_EDGE_MARGIN).max(0.0);
    (safe_dx.clamp(-max_dx, max_dx), safe_dy.clamp(-max_dy, max_dy))
}

fn encode_drag_origin(start_x: f32, start_y: f32, base_dx: f32, base_dy: f32) -> String {
    format!("{start_x:.2},{start_y:.2},{base_dx:.2},{base_dy:.2}")
}

fn decode_drag_origin(raw: &str) -> Option<(f32, f32, f32, f32)> {
    let mut parts = raw.split(',');
    let sx = parts.next()?.trim().parse::<f32>().ok()?;
    let sy = parts.next()?.trim().parse::<f32>().ok()?;
    let bx = parts.next()?.trim().parse::<f32>().ok()?;
    let by = parts.next()?.trim().parse::<f32>().ok()?;
    if parts.next().is_some()
        || !sx.is_finite()
        || !sy.is_finite()
        || !bx.is_finite()
        || !by.is_finite()
    {
        return None;
    }
    Some((sx, sy, bx, by))
}

fn parse_modal_offset_pair(ui_strings: &HashMap<String, String>) -> (f32, f32) {
    let dx = ui_strings
        .get(WF_MODAL_KEY_OFFSET_X)
        .and_then(|s| s.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(0.0);
    let dy = ui_strings
        .get(WF_MODAL_KEY_OFFSET_Y)
        .and_then(|s| s.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(0.0);
    (dx, dy)
}

fn reset_modal_offset_map(ui_strings: &mut HashMap<String, String>) {
    ui_strings.remove(WF_MODAL_KEY_DRAG_ORIGIN);
    ui_strings.insert(WF_MODAL_KEY_OFFSET_X.into(), "0".into());
    ui_strings.insert(WF_MODAL_KEY_OFFSET_Y.into(), "0".into());
}

impl SettingsAppView {
    /// 重置动作流编辑器弹窗位置至正中并清除拖动会话（每次打开弹窗或双击顶栏时调用）
    pub(super) fn reset_workflow_modal_position(&mut self) {
        reset_modal_offset_map(&mut self.ui_strings);
    }

    /// 优雅关闭动作流编辑器弹窗并清理草稿与拖动状态（绝不改变底层列表滚动位置）
    pub(crate) fn close_workflow_editor_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.wf_create_open = false;
        self.ui_strings.remove("wf_editing_id");
        self.ui_flags.insert("wf_duplicating_preset".into(), false);
        self.reset_workflow_modal_position();
        if let Some(inp) = self.try_lazy_input(LazyInputSlot::WfName).cloned() {
            inp.update(cx, |s, cx| s.set_value("", window, cx));
        }
        if let Some(inp) = self.try_lazy_input(LazyInputSlot::WfDesc).cloned() {
            inp.update(cx, |s, cx| s.set_value("", window, cx));
        }
        self.load_workflow_script_draft(None, window, cx);
        self.load_workflow_extended_draft(None, window, cx);
        self.load_workflow_category_draft(None, window, cx);
        cx.notify();
    }

    /// 渲染「新建 / 编辑 / 复制改写自定义动作流」可拖动居中浮层弹窗（由 `settings_view.rs` 顶层视口挂载，
    /// 独立于主内容区滚动容器，底层动作流列表位置 100% 保持不动）
    pub(crate) fn render_workflow_editor_modal(
        &mut self,
        pal: GpuiPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.wf_create_open || self.active_page != "workflows" {
            return None;
        }

        let vp = window.viewport_size();
        let vp_w = f32::from(vp.width);
        let vp_h = f32::from(vp.height);
        let (modal_w, modal_max_h) = compute_workflow_modal_size(vp_w, vp_h);
        let modal_is_narrow = modal_w < 620.0;

        let (raw_dx, raw_dy) = parse_modal_offset_pair(&self.ui_strings);
        let (clamped_dx, clamped_dy) =
            clamp_workflow_modal_offset(raw_dx, raw_dy, vp_w, vp_h, modal_w, modal_max_h);
        let is_dragging = self.ui_strings.contains_key(WF_MODAL_KEY_DRAG_ORIGIN);
        let is_offset = clamped_dx.abs() > 1.0 || clamped_dy.abs() > 1.0;

        let editing_id = self
            .ui_strings
            .get("wf_editing_id")
            .cloned()
            .unwrap_or_default();
        let is_editing = !editing_id.is_empty();
        let is_duplicating = self
            .ui_flags
            .get("wf_duplicating_preset")
            .copied()
            .unwrap_or(false);
        let draft_input = self
            .ui_strings
            .get("wf_draft_input")
            .cloned()
            .unwrap_or_else(|| self.wf_new_input.to_string());
        let draft_output = self
            .ui_strings
            .get("wf_draft_output")
            .cloned()
            .unwrap_or_else(|| self.wf_new_output.to_string());
        let draft_steps: Vec<String> = self.read_workflow_draft_steps();

        let mut draft_preview_chips: Vec<(String, u32)> =
            vec![(workflow_token_zh(&draft_input), pal.accent_hex)];
        for st in &draft_steps {
            draft_preview_chips.push((workflow_token_zh(st), pal.accent_hex));
        }
        draft_preview_chips.push((workflow_token_zh(&draft_output), pal.accent_hex));

        let category_selector_el = self.render_workflow_category_selector(pal, window, cx);
        let composer_body_el = self.render_workflow_composer_body(
            &draft_input,
            &draft_steps,
            &draft_output,
            pal,
            modal_is_narrow,
            window,
            cx,
        );

        let wf_name_input = self.lazy_input(LazyInputSlot::WfName);
        let wf_desc_input = self.lazy_input(LazyInputSlot::WfDesc);

        let modal_title = if is_editing {
            i18n::t_or(
                "workflows.form_edit_title",
                "编辑自定义动作流",
                "Edit Custom Workflow",
            )
        } else if is_duplicating {
            i18n::t_or(
                "workflows.form_duplicate_title",
                "基于预设复制改写",
                "Customize from Preset",
            )
        } else {
            i18n::t_or(
                "workflows.form_create_title",
                "新建自定义动作流",
                "New Custom Workflow",
            )
        };

        let draft_steps_for_save = draft_steps.clone();
        let draft_input_for_save = draft_input.clone();
        let draft_output_for_save = draft_output.clone();
        let editing_id_for_save = editing_id.clone();

        let header = h_dir()
            .id("wf-editor-modal-header")
            .w_full()
            .flex_shrink_0()
            .px(px(16.0))
            .py(px(12.0))
            .border_b_1()
            .border_color(pal.divider)
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .when(is_dragging, |d| d.cursor_grabbing())
            .when(!is_dragging, |d| d.cursor_grab())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if ev.click_count >= 2 {
                        this.reset_workflow_modal_position();
                        cx.notify();
                        return;
                    }
                    let mx = f32::from(ev.position.x);
                    let my = f32::from(ev.position.y);
                    this.ui_strings.insert(
                        WF_MODAL_KEY_DRAG_ORIGIN.into(),
                        encode_drag_origin(mx, my, clamped_dx, clamped_dy),
                    );
                    cx.notify();
                }),
            )
            .child(
                h_dir()
                    .flex_1()
                    .min_w_0()
                    .gap(px(8.0))
                    .items_center()
                    .flex_wrap()
                    .child(
                        lucide_svg("grip-vertical", 14.0)
                            .flex_shrink_0()
                            .text_color(pal.text_muted),
                    )
                    .child(
                        div()
                            .size(px(30.0))
                            .flex_shrink_0()
                            .rounded(px(8.0))
                            .bg(pal.accent_soft)
                            .border_1()
                            .border_color(pal.accent_border)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(lucide_svg("zap", 15.0).text_color(pal.accent_text)),
                    )
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(modal_title),
                    )
                    .when(is_editing, |r| {
                        r.child(status_pill(
                            pal.accent,
                            i18n::t_or("workflows.form_badge_edit", "编辑模式", "Editing"),
                            pal,
                        ))
                    })
                    .when(!is_editing && is_duplicating, |r| {
                        r.child(status_pill(
                            pal.accent,
                            i18n::t_or("workflows.form_badge_copy", "副本草稿", "Draft Copy"),
                            pal,
                        ))
                    }),
            )
            .child(
                h_dir()
                    .flex_shrink_0()
                    .gap(px(4.0))
                    .items_center()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .when(is_offset, |r| {
                        r.child(
                            icon_button(
                                "wf-modal-recenter",
                                "rotate-ccw",
                                i18n::t_or(
                                    "workflows.modal_recenter_tip",
                                    "恢复居中位置",
                                    "Recenter dialog",
                                ),
                                28.0,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reset_workflow_modal_position();
                                cx.notify();
                            })),
                        )
                    })
                    .child(
                        icon_button(
                            "wf-modal-close",
                            "x",
                            i18n::t_or("workflows.modal_close_tip", "关闭 (Esc)", "Close (Esc)"),
                            28.0,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.close_workflow_editor_modal(window, cx);
                        })),
                    ),
            );

        let body = div()
            .id("wf-editor-modal-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .p(px(16.0))
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(px(12.0))
                    .child(
                        div()
                            .w_full()
                            .px(px(11.0))
                            .py(px(8.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .child(sys_pipeline_flow_chips(&draft_preview_chips, pal)),
                    )
                    .child(
                        div()
                            .flex()
                            .w_full()
                            .when(modal_is_narrow, |d| d.flex_col())
                            .when(!modal_is_narrow, |d| d.flex_row_dir())
                            .gap(px(10.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(t3k_input(wf_name_input, BTN_H_STANDARD).cleanable(true)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(t3k_input(wf_desc_input, BTN_H_STANDARD).cleanable(true)),
                            ),
                    )
                    .child(category_selector_el)
                    .child(composer_body_el),
            );

        let footer = h_dir()
            .id("wf-editor-modal-footer")
            .w_full()
            .flex_shrink_0()
            .px(px(16.0))
            .py(px(11.0))
            .border_t_1()
            .border_color(pal.divider)
            .bg(pal.surface_elevated)
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap(px(10.0))
            .child(
                h_dir()
                    .flex_1()
                    .min_w_0()
                    .gap(px(6.0))
                    .items_center()
                    .child(
                        lucide_svg("grip-vertical", 12.5)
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
                                "workflows.modal_drag_hint",
                                "拖动顶栏可移动窗口 · 双击顶栏回中",
                                "Drag header to move · Double-click header to recenter",
                            )),
                    ),
            )
            .child(
                h_dir()
                    .flex_shrink_0()
                    .gap(px(8.0))
                    .items_center()
                    .child(
                        std_button("wf-create-cancel", i18n::tr_zh_str("取消"), BTN_H_STANDARD)
                            .ghost()
                            .flex_shrink_0()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_workflow_editor_modal(window, cx);
                            })),
                    )
                    .child(
                        std_button(
                            "wf-create-save",
                            if is_editing {
                                i18n::t_or("workflows.form_save_edit", "保存修改", "Save Changes")
                            } else {
                                i18n::t_or("workflows.form_save_new", "保存动作流", "Save Workflow")
                            },
                            BTN_H_STANDARD,
                        )
                        .primary()
                        .flex_shrink_0()
                        .icon(t3k_btn_icon("check"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let name = this
                                .lazy_input(LazyInputSlot::WfName)
                                .read(cx)
                                .value()
                                .trim()
                                .to_string();
                            if name.is_empty() {
                                this.toast_text = Some((
                                    i18n::t_or_str(
                                        "workflows.form_name_required",
                                        "请先填写动作流名称",
                                        "Please enter a workflow name",
                                    ),
                                    true,
                                ));
                                cx.notify();
                                return;
                            }
                            let desc = this
                                .lazy_input(LazyInputSlot::WfDesc)
                                .read(cx)
                                .value()
                                .trim()
                                .to_string();
                            let editing_existing = !editing_id_for_save.is_empty();
                            let wf_id = if editing_existing {
                                editing_id_for_save.clone()
                            } else {
                                let unix_ms = SystemTime::now()
                                    .duration_since(UNIX_EPOCH)
                                    .map(|d| d.as_millis())
                                    .unwrap_or(0);
                                format!("workflow.custom_{unix_ms}")
                            };
                            let existing_wf = if editing_existing {
                                this.workflows_catalog.iter().find(|w| {
                                    w.get("id").and_then(Value::as_str) == Some(wf_id.as_str())
                                })
                            } else {
                                None
                            };
                            let keep_enabled = existing_wf
                                .and_then(|w| w.get("enabled").and_then(Value::as_bool))
                                .unwrap_or(true);
                            let keep_hotkey = existing_wf
                                .and_then(|w| w.get("hotkey").and_then(Value::as_str))
                                .unwrap_or("")
                                .to_string();
                            let (lua_script, external_script) =
                                this.collect_workflow_script_payload(cx);
                            let ext_interp_path = external_script
                                .get("interpreterPath")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let draft_category = this.collect_workflow_category_draft(cx);
                            let (mouse_drag_trigger, step_pattern, step_replacement, draft_icon) =
                                this.collect_workflow_extended_payload(&draft_input_for_save, cx);
                            let app_blacklist = this.collect_workflow_app_blacklist(
                                &draft_input_for_save,
                                existing_wf,
                                cx,
                            );
                            let payload = json!({
                                "id": wf_id,
                                "name": name,
                                "description": desc,
                                "category": draft_category,
                                "enabled": keep_enabled,
                                "hotkey": keep_hotkey,
                                "input": draft_input_for_save,
                                "steps": draft_steps_for_save,
                                "output": draft_output_for_save,
                                "icon": draft_icon,
                                "mouseDragTrigger": mouse_drag_trigger,
                                "appBlacklist": app_blacklist,
                                "stepPattern": step_pattern,
                                "stepReplacement": step_replacement,
                                "luaScript": lua_script,
                                "externalInterpreterPath": ext_interp_path,
                                "externalScript": external_script,
                            });
                            this.ui_values
                                .insert("wf_draft_steps".into(), json!([this.wf_new_step]));
                            this.close_workflow_editor_modal(window, cx);
                            this.invoke_host_action_and_refresh(
                                "workflow.save",
                                payload,
                                if editing_existing {
                                    i18n::tr_zh_str("已更新自定义动作流")
                                } else {
                                    i18n::tr_zh_str("已创建并保存自定义动作流")
                                },
                                "workflows",
                                cx,
                            );
                        })),
                    ),
            );

        Some(
            div()
                .id("wf-editor-modal-backdrop")
                .absolute()
                .inset_0()
                .bg(pal.modal_scrim)
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .p(px(12.0))
                .when(is_dragging, |d| d.cursor_grabbing())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        this.close_workflow_editor_modal(window, cx);
                    }),
                )
                .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                    let Some(origin_raw) = this.ui_strings.get(WF_MODAL_KEY_DRAG_ORIGIN).cloned()
                    else {
                        return;
                    };
                    if ev.pressed_button != Some(MouseButton::Left) {
                        this.ui_strings.remove(WF_MODAL_KEY_DRAG_ORIGIN);
                        cx.notify();
                        return;
                    }
                    let Some((sx, sy, bx, by)) = decode_drag_origin(&origin_raw) else {
                        this.ui_strings.remove(WF_MODAL_KEY_DRAG_ORIGIN);
                        cx.notify();
                        return;
                    };
                    let raw_next_dx = bx + (f32::from(ev.position.x) - sx);
                    let raw_next_dy = by + (f32::from(ev.position.y) - sy);
                    let (next_dx, next_dy) = clamp_workflow_modal_offset(
                        raw_next_dx,
                        raw_next_dy,
                        vp_w,
                        vp_h,
                        modal_w,
                        modal_max_h,
                    );
                    this.ui_strings
                        .insert(WF_MODAL_KEY_OFFSET_X.into(), format!("{next_dx:.2}"));
                    this.ui_strings
                        .insert(WF_MODAL_KEY_OFFSET_Y.into(), format!("{next_dy:.2}"));
                    cx.notify();
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _ev: &MouseUpEvent, _, cx| {
                        if this.ui_strings.remove(WF_MODAL_KEY_DRAG_ORIGIN).is_some() {
                            cx.notify();
                        }
                    }),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _ev: &MouseUpEvent, _, cx| {
                        if this.ui_strings.remove(WF_MODAL_KEY_DRAG_ORIGIN).is_some() {
                            cx.notify();
                        }
                    }),
                )
                .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                    if ev.keystroke.key.eq_ignore_ascii_case("escape") {
                        cx.stop_propagation();
                        this.close_workflow_editor_modal(window, cx);
                    }
                }))
                .child(
                    v_flex()
                        .id("wf-editor-modal-card")
                        .relative()
                        .left(px(clamped_dx))
                        .top(px(clamped_dy))
                        .w(px(modal_w))
                        .max_w_full()
                        .max_h(px(modal_max_h))
                        .rounded(px(R_OVERLAY))
                        .bg(pal.overlay_bg)
                        .border_1()
                        .border_color(pal.overlay_border)
                        .shadow(floating_shadows(pal.dark))
                        .overflow_hidden()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.cancel_hotkey_recording_from_outside_mouse_down(cx);
                            }),
                        )
                        .child(header)
                        .child(body)
                        .child(footer),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_workflow_modal_offset_keeps_modal_inside_viewport() {
        // 1280x800 视口，弹窗 820x672：最大允许水平偏移 (1280-820)/2 - 12 = 218，垂直 (800-672)/2 - 12 = 52
        assert_eq!(
            clamp_workflow_modal_offset(50.0, -20.0, 1280.0, 800.0, 820.0, 672.0),
            (50.0, -20.0)
        );
        assert_eq!(
            clamp_workflow_modal_offset(999.0, -999.0, 1280.0, 800.0, 820.0, 672.0),
            (218.0, -52.0)
        );
        assert_eq!(
            clamp_workflow_modal_offset(-500.0, 300.0, 1280.0, 800.0, 820.0, 672.0),
            (-218.0, 52.0)
        );
        // 弹窗尺寸接近或超过视口时强制夹紧归零，绝不跑出屏幕
        assert_eq!(
            clamp_workflow_modal_offset(120.0, 80.0, 820.0, 680.0, 820.0, 680.0),
            (0.0, 0.0)
        );
        assert_eq!(
            clamp_workflow_modal_offset(-40.0, 40.0, 600.0, 500.0, 820.0, 680.0),
            (0.0, 0.0)
        );
    }

    #[test]
    fn clamp_workflow_modal_offset_handles_negative_zero_and_non_finite_bounds() {
        assert_eq!(
            clamp_workflow_modal_offset(100.0, 100.0, -1280.0, 800.0, 820.0, 600.0),
            (0.0, 0.0)
        );
        assert_eq!(
            clamp_workflow_modal_offset(100.0, 100.0, 1280.0, 0.0, 820.0, 600.0),
            (0.0, 0.0)
        );
        assert_eq!(
            clamp_workflow_modal_offset(100.0, 100.0, 1280.0, 800.0, -10.0, 600.0),
            (0.0, 0.0)
        );
        assert_eq!(
            clamp_workflow_modal_offset(100.0, 100.0, 1280.0, 800.0, 820.0, -50.0),
            (0.0, 0.0)
        );
        assert_eq!(
            clamp_workflow_modal_offset(f32::NAN, f32::INFINITY, 1280.0, 800.0, 820.0, 600.0),
            (0.0, 0.0)
        );
        assert_eq!(
            clamp_workflow_modal_offset(30.0, 20.0, f32::NAN, 800.0, 820.0, 600.0),
            (0.0, 0.0)
        );
    }

    #[test]
    fn double_click_recenter_and_drag_origin_roundtrip() {
        let mut ui_strings = HashMap::new();
        ui_strings.insert(WF_MODAL_KEY_OFFSET_X.into(), "145.50".into());
        ui_strings.insert(WF_MODAL_KEY_OFFSET_Y.into(), "-36.25".into());
        ui_strings.insert(
            WF_MODAL_KEY_DRAG_ORIGIN.into(),
            encode_drag_origin(420.0, 180.0, 145.5, -36.25),
        );

        assert_eq!(parse_modal_offset_pair(&ui_strings), (145.5, -36.25));
        assert_eq!(
            decode_drag_origin(ui_strings.get(WF_MODAL_KEY_DRAG_ORIGIN).unwrap()),
            Some((420.0, 180.0, 145.5, -36.25))
        );

        // 双击顶栏回中后偏移归零且拖动起点被彻底清除
        reset_modal_offset_map(&mut ui_strings);
        assert_eq!(parse_modal_offset_pair(&ui_strings), (0.0, 0.0));
        assert!(!ui_strings.contains_key(WF_MODAL_KEY_DRAG_ORIGIN));

        // 畸形拖动起点安全返回 None 不 panic
        assert_eq!(decode_drag_origin(""), None);
        assert_eq!(decode_drag_origin("1,2,3"), None);
        assert_eq!(decode_drag_origin("1,2,NaN,4"), None);
    }

    #[test]
    fn compute_workflow_modal_size_respects_92vw_820px_and_84vh_caps() {
        // 大屏 1440x900：宽封顶 820px，高 900 * 0.84 = 756px
        let (w, h) = compute_workflow_modal_size(1440.0, 900.0);
        assert!((w - 820.0).abs() < 0.01);
        assert!((h - 756.0).abs() < 0.01);

        // 中屏 800x600：宽 800 * 0.92 = 736px，高 600 * 0.84 = 504px
        let (w2, h2) = compute_workflow_modal_size(800.0, 600.0);
        assert!((w2 - 736.0).abs() < 0.01);
        assert!((h2 - 504.0).abs() < 0.01);

        // 非法负尺寸安全兜底
        assert_eq!(compute_workflow_modal_size(-100.0, 0.0), (320.0, 320.0));
    }

    #[test]
    fn workflow_modal_icons_are_statically_embedded() {
        use gpui_kit::AssetSource as _;
        for icon in ["grip-vertical", "zap", "rotate-ccw", "x", "check"] {
            let path = crate::assets_icons::t3k_icon_path(icon);
            let loaded = crate::assets_icons::Tools3000Assets
                .load(path.as_ref())
                .expect("load icon ok");
            assert!(loaded.is_some(), "missing embedded svg for modal icon {icon} -> {path}");
        }
    }
}
