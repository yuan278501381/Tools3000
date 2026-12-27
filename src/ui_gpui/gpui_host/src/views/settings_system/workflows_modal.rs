// ─────────────────────────────────────────────────────────────────────────────
// settings_system/workflows_modal.rs — Apple Shortcuts × Linear × Raycast 风格动作流弹窗
//
// 职责：
//   1. 低认知负荷「单焦点因果流」可拖动居中浮层弹窗（min(92vw, 720px) × 84vh），
//      保留底层动作流列表当前滚动位置；
//   2. 顶部极简收口（新建态按需展开「套用模板」条 + 名称/分组单行化），
//      核心舞台三段式纵向因果流（① 触发来源 → ② 处理步骤 → ③ 输出结果）；
//   3. 底部「更多触发与选项」单行折叠抽屉（默认收起并自动回显已配摘要，展开呈现
//      精简直框触发与简要描述），100% 保留全部底层保存契约与冲突仲裁能力。
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::{
    AnyElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
};

use super::workflows_drag::{
    detect_windowkit_alt_drag_conflict, format_mouse_drag_trigger_label,
    normalize_mouse_drag_trigger, parse_app_blacklist_csv,
};
use super::workflows_picker::{BiText, PickerMode};
use super::*;
use crate::ui_primitives::{floating_shadows, R_OVERLAY};

const WF_MODAL_MAX_WIDTH: f32 = 720.0;
const WF_MODAL_WIDTH_RATIO: f32 = 0.92;
const WF_MODAL_HEIGHT_RATIO: f32 = 0.84;
const WF_MODAL_EDGE_MARGIN: f32 = 12.0;

const WF_MODAL_KEY_OFFSET_X: &str = "wf_modal_offset_x";
const WF_MODAL_KEY_OFFSET_Y: &str = "wf_modal_offset_y";
const WF_MODAL_KEY_DRAG_ORIGIN: &str = "wf_modal_drag_origin";

pub(super) const WF_MODAL_FLAG_TEMPLATES_OPEN: &str = "wf_templates_open";
pub(super) const WF_MODAL_FLAG_ADVANCED_OPEN: &str = "wf_advanced_open";
pub(super) const WF_MODAL_FLAG_CATEGORY_OPEN: &str = "wf_category_open";

/// 根据当前视口尺寸计算动作流编辑器弹窗的宽度 `min(92vw, 720px)` 与最大高度 `84vh`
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

/// 统一重置弹窗全部渐进披露态与位置（确保模板条、步骤选择器、分组条与进阶抽屉均默认收起）
pub(super) fn reset_workflow_modal_disclosure_state(
    ui_flags: &mut HashMap<String, bool>,
    ui_strings: &mut HashMap<String, String>,
) {
    ui_flags.insert(WF_MODAL_FLAG_TEMPLATES_OPEN.into(), false);
    ui_flags.insert(WF_MODAL_FLAG_ADVANCED_OPEN.into(), false);
    ui_flags.insert(WF_MODAL_FLAG_CATEGORY_OPEN.into(), false);
    ui_flags.insert("wf_picker_show_all".into(), false);
    ui_strings.insert("wf_picker_mode".into(), String::new());
    ui_strings.insert("wf_picker_query".into(), String::new());
    reset_modal_offset_map(ui_strings);
}

/// 读取当前弹窗渐进披露态 `(templates_open, advanced_open, category_open, picker_mode)`（全部默认收起）
pub(super) fn read_workflow_modal_disclosure_flags(
    ui_flags: &HashMap<String, bool>,
    ui_strings: &HashMap<String, String>,
) -> (bool, bool, bool, PickerMode) {
    let templates_open = ui_flags
        .get(WF_MODAL_FLAG_TEMPLATES_OPEN)
        .copied()
        .unwrap_or(false);
    let advanced_open = ui_flags
        .get(WF_MODAL_FLAG_ADVANCED_OPEN)
        .copied()
        .unwrap_or(false);
    let category_open = ui_flags
        .get(WF_MODAL_FLAG_CATEGORY_OPEN)
        .copied()
        .unwrap_or(false);
    let picker_mode = PickerMode::parse(
        ui_strings
            .get("wf_picker_mode")
            .map(String::as_str)
            .unwrap_or(""),
    );
    (templates_open, advanced_open, category_open, picker_mode)
}

/// 生成底部「更多触发与选项」折叠态右侧自动回显摘要（如 `拖框：Alt + 左键框选 · 已填描述 · 排除 2 个应用`）
pub(super) fn build_workflow_advanced_summary(
    draft_input: &str,
    mouse_drag_trigger: &str,
    desc_text: &str,
    blacklist_count: usize,
) -> String {
    let mut parts: Vec<String> = Vec::with_capacity(3);
    if draft_input.trim() == "region_capture" {
        let norm_drag = normalize_mouse_drag_trigger(mouse_drag_trigger);
        if !norm_drag.is_empty() {
            let drag_lbl = format_mouse_drag_trigger_label(&norm_drag);
            if !drag_lbl.is_empty() {
                let tmpl = i18n::t_or_str("", "拖框：{{trigger}}", "Drag: {{trigger}}");
                parts.push(tools3000_settings_model::i18n::format_interpolated(
                    &tmpl,
                    &[("trigger", drag_lbl.as_str())],
                    is_rtl(),
                ));
            }
            if blacklist_count > 0 {
                let cnt = blacklist_count.to_string();
                let tmpl = i18n::t_or_str("", "排除 {{count}} 个应用", "{{count}} excluded");
                parts.push(tools3000_settings_model::i18n::format_interpolated(
                    &tmpl,
                    &[("count", cnt.as_str())],
                    is_rtl(),
                ));
            }
        }
    }
    if !desc_text.trim().is_empty() {
        parts.push(i18n::t_or_str("", "已填描述", "Description set"));
    }
    parts.join(" · ")
}

impl SettingsAppView {
    /// 重置动作流编辑器弹窗位置至正中并清除拖动会话（双击顶栏或点击回中时调用）
    pub(super) fn reset_workflow_modal_position(&mut self) {
        reset_modal_offset_map(&mut self.ui_strings);
    }

    /// 弹窗打开/关闭时统一复位位置与全部折叠态（保证新建/编辑/复制改写首次呈现零噪音）
    pub(super) fn reset_workflow_modal_open_state(&mut self) {
        reset_workflow_modal_disclosure_state(&mut self.ui_flags, &mut self.ui_strings);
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
        self.ui_flags.insert("wf_editor_drag_hovered".into(), false);
        self.reset_workflow_modal_open_state();
        self.sync_recording_pause_state();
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

    /// 渲染「新建 / 编辑 / 复制改写动作流」可拖动居中浮层弹窗（由 `settings_view.rs` 顶层视口挂载，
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
        let modal_is_narrow = modal_w < 580.0;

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
        let draft_mouse_drag = self
            .ui_strings
            .get("wf_draft_mouse_drag")
            .cloned()
            .unwrap_or_default();

        let (templates_open, advanced_open, category_open, _picker_mode) =
            read_workflow_modal_disclosure_flags(&self.ui_flags, &self.ui_strings);
        let show_templates_bar = !is_editing && templates_open;

        // 实时读取当前分组、描述与排除应用数量（即使抽屉收起也能准确回显摘要）
        let current_cat = self.collect_workflow_category_draft(cx);
        let cat_pill_label = if current_cat.is_empty() {
            i18n::tr_zh_str("默认")
        } else {
            i18n::tr_zh_str(&current_cat)
        };
        let cat_drawer_el = if category_open {
            Some(self.render_workflow_category_selector(pal, window, cx))
        } else {
            None
        };

        let composer_body_el = self.render_workflow_composer_body(
            &draft_input,
            &draft_steps,
            &draft_output,
            pal,
            modal_is_narrow,
            window,
            cx,
        );

        let templates_bar_el = if show_templates_bar {
            Some(self.render_wf_templates_bar(pal, cx))
        } else {
            None
        };

        let drag_box_el = if advanced_open && draft_input == "region_capture" {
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
            Some(self.render_wf_drag_trigger_box(&draft_mouse_drag, &bl_inp, pal, cx))
        } else {
            None
        };

        let wf_name_input = self.lazy_input(LazyInputSlot::WfName).clone();
        let wf_desc_input = self.lazy_input(LazyInputSlot::WfDesc).clone();
        let desc_value = wf_desc_input.read(cx).value().to_string();
        let blacklist_count = self
            .inputs.text_inputs
            .get("wf-drag-blacklist")
            .map(|e| parse_app_blacklist_csv(&e.read(cx).value()).len())
            .unwrap_or(0);
        let advanced_summary = build_workflow_advanced_summary(
            &draft_input,
            &draft_mouse_drag,
            &desc_value,
            blacklist_count,
        );
        let has_drag_conflict = draft_input == "region_capture"
            && detect_windowkit_alt_drag_conflict(
                &draft_mouse_drag,
                self.domains.get("window_manager"),
            )
            .is_some();

        let modal_title = if is_editing {
            i18n::t_or("", "编辑动作流", "Edit Workflow")
        } else if is_duplicating {
            i18n::t_or("", "复制改写动作流", "Customize Copy")
        } else {
            i18n::t_or("", "新建动作流", "New Workflow")
        };

        let header_drag_tip = i18n::t_or(
            "workflows.modal_drag_hint",
            "拖动顶栏可移动窗口 · 双击顶栏回中",
            "Drag header to move · Double-click header to recenter",
        );

        let draft_steps_for_save = draft_steps.clone();
        let draft_input_for_save = draft_input.clone();
        let draft_output_for_save = draft_output.clone();
        let editing_id_for_save = editing_id.clone();

        let header = h_dir()
            .id("wf-editor-modal-header")
            .w_full()
            .flex_shrink_0()
            .px(px(16.0))
            .py(px(11.0))
            .border_b_1()
            .border_color(pal.divider)
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .when(is_dragging, |d| d.cursor_grabbing())
            .when(!is_dragging, |d| d.cursor_grab())
            .tooltip(move |w, cx| Tooltip::new(header_drag_tip.clone()).build(w, cx))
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
                    .child(
                        lucide_svg("grip-vertical", 13.5)
                            .flex_shrink_0()
                            .text_color(pal.text_muted),
                    )
                    .child(
                        div()
                            .size(px(26.0))
                            .flex_shrink_0()
                            .rounded(px(7.0))
                            .bg(pal.accent_soft)
                            .border_1()
                            .border_color(pal.accent_border)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(lucide_svg("zap", 13.5).text_color(pal.accent_text)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(modal_title),
                    ),
            )
            .child(
                h_dir()
                    .flex_shrink_0()
                    .gap(px(5.0))
                    .items_center()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .when(!is_editing, |r| {
                        r.child(
                            h_dir()
                                .id("wf-templates-toggle")
                                .h(crate::typography::spx(BTN_H_COMPACT))
                                .px(px(9.5))
                                .rounded(px(R_CONTROL))
                                .gap(px(5.0))
                                .items_center()
                                .cursor_pointer()
                                .bg(if templates_open {
                                    pal.accent_soft
                                } else {
                                    pal.surface_elevated
                                })
                                .border_1()
                                .border_color(if templates_open {
                                    pal.accent_border
                                } else {
                                    pal.border_hairline
                                })
                                .hover(move |s| {
                                    s.bg(pal.wash).border_color(pal.accent_border)
                                })
                                .child(
                                    lucide_svg("sparkles", 12.5)
                                        .flex_shrink_0()
                                        .text_color(pal.accent_text),
                                )
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if templates_open {
                                            pal.accent_text
                                        } else {
                                            pal.text_primary
                                        })
                                        .whitespace_nowrap()
                                        .child(i18n::t_or("", "套用模板", "Templates")),
                                )
                                .child(
                                    lucide_svg(
                                        if templates_open {
                                            "chevron-up"
                                        } else {
                                            "chevron-down"
                                        },
                                        12.0,
                                    )
                                    .flex_shrink_0()
                                    .text_color(if templates_open {
                                        pal.accent_text
                                    } else {
                                        pal.text_muted
                                    }),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.ui_flags.insert(
                                        WF_MODAL_FLAG_TEMPLATES_OPEN.into(),
                                        !templates_open,
                                    );
                                    cx.notify();
                                })),
                        )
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

        let cat_tip = i18n::t_or("", "切换所属分组", "Change category");
        let has_custom_cat = !current_cat.is_empty();

        let identity_row = div()
            .flex()
            .w_full()
            .min_w_0()
            .when(modal_is_narrow, |d| d.flex_col())
            .when(!modal_is_narrow, |d| d.flex_row_dir().items_center())
            .gap(px(8.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(t3k_input(&wf_name_input, BTN_H_STANDARD).cleanable(true)),
            )
            .child(
                h_dir()
                    .id("wf-cat-pill-toggle")
                    .h(crate::typography::spx(BTN_H_STANDARD))
                    .flex_shrink_0()
                    .px(px(10.5))
                    .rounded(px(R_CONTROL))
                    .gap(px(5.5))
                    .items_center()
                    .cursor_pointer()
                    .bg(if category_open {
                        pal.surface_bg
                    } else {
                        pal.surface_elevated
                    })
                    .border_1()
                    .border_color(if category_open {
                        pal.accent_border
                    } else {
                        pal.border_hairline
                    })
                    .hover(move |s| s.bg(pal.wash).border_color(pal.border_subtle))
                    .tooltip(move |w, cx| Tooltip::new(cat_tip.clone()).build(w, cx))
                    .child(lucide_svg("folder", 13.0).flex_shrink_0().text_color(
                        if has_custom_cat || category_open {
                            pal.accent_text
                        } else {
                            pal.text_muted
                        },
                    ))
                    .child(
                        div()
                            .max_w(px(140.0))
                            .truncate()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_primary)
                            .whitespace_nowrap()
                            .child(cat_pill_label),
                    )
                    .child(
                        lucide_svg(
                            if category_open {
                                "chevron-up"
                            } else {
                                "chevron-down"
                            },
                            12.0,
                        )
                        .flex_shrink_0()
                        .text_color(pal.text_muted),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.ui_flags
                            .insert(WF_MODAL_FLAG_CATEGORY_OPEN.into(), !category_open);
                        cx.notify();
                    })),
            );

        let advanced_drawer = v_flex()
            .w_full()
            .min_w_0()
            .gap(px(8.0))
            .pt(px(4.0))
            .border_t_1()
            .border_color(pal.divider)
            .child(
                h_dir()
                    .id("wf-advanced-drawer-toggle")
                    .w_full()
                    .min_w_0()
                    .px(px(10.0))
                    .py(px(7.5))
                    .rounded(px(R_CONTROL))
                    .cursor_pointer()
                    .bg(if advanced_open {
                        pal.surface_elevated
                    } else {
                        pal.surface_bg
                    })
                    .border_1()
                    .border_color(if has_drag_conflict {
                        pal.warning
                    } else if advanced_open {
                        pal.accent_border
                    } else {
                        pal.border_hairline
                    })
                    .hover(move |s| s.bg(pal.wash))
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                lucide_svg(
                                    if advanced_open {
                                        "chevron-down"
                                    } else {
                                        icon_chevron_forward()
                                    },
                                    13.0,
                                )
                                .flex_shrink_0()
                                .text_color(pal.text_muted),
                            )
                            .child(
                                lucide_svg("sliders-horizontal", 13.0)
                                    .flex_shrink_0()
                                    .text_color(if advanced_open || !advanced_summary.is_empty() {
                                        pal.accent_text
                                    } else {
                                        pal.text_muted
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .whitespace_nowrap()
                                    .child(i18n::t_or(
                                        "",
                                        "更多触发与选项",
                                        "More Triggers & Options",
                                    )),
                            ),
                    )
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .justify_end()
                            .gap(px(5.0))
                            .items_center()
                            .when(has_drag_conflict, |row| {
                                row.child(
                                    lucide_svg("circle-alert", 12.5)
                                        .flex_shrink_0()
                                        .text_color(pal.warning),
                                )
                            })
                            .when(!advanced_summary.is_empty(), |row| {
                                row.child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if has_drag_conflict {
                                            pal.warning
                                        } else {
                                            pal.text_muted
                                        })
                                        .child(advanced_summary),
                                )
                            }),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let next_open = !advanced_open;
                        this.ui_flags
                            .insert(WF_MODAL_FLAG_ADVANCED_OPEN.into(), next_open);
                        if !next_open {
                            this.ui_flags.insert("wf_editor_drag_hovered".into(), false);
                        } else {
                            this.window_active = true;
                        }
                        this.sync_recording_pause_state();
                        cx.notify();
                    })),
            )
            .when(advanced_open, |col| {
                let has_drag_section = drag_box_el.is_some();
                col.child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .p(px(11.0))
                        .rounded(px(R_CONTROL))
                        .bg(pal.surface_elevated)
                        .border_1()
                        .border_color(pal.border_hairline)
                        .gap(px(11.0))
                        .when_some(drag_box_el, |inner, box_ui| inner.child(box_ui))
                        .child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .when(has_drag_section, |d| {
                                    d.pt(px(9.0)).border_t_1().border_color(pal.border_hairline)
                                })
                                .gap(px(5.0))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_secondary)
                                        .child(i18n::t_or(
                                            "",
                                            "简要描述（可选）",
                                            "Description (Optional)",
                                        )),
                                )
                                .child(
                                    div().w_full().min_w_0().child(
                                        t3k_input(&wf_desc_input, BTN_H_STANDARD).cleanable(true),
                                    ),
                                ),
                        ),
                )
            });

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
                    .when_some(templates_bar_el, |col, bar| col.child(bar))
                    .child(identity_row)
                    .when_some(cat_drawer_el, |col, cat_el| {
                        col.child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .p(px(10.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.accent_border)
                                .gap(px(7.0))
                                .child(cat_el)
                                .child(
                                    h_dir().w_full().justify_end().child(
                                        std_button(
                                            "wf-cat-collapse",
                                            i18n::t_or("workflows.picker_close", "收起", "Done"),
                                            BTN_H_COMPACT,
                                        )
                                        .ghost()
                                        .icon(t3k_btn_icon("check"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.ui_flags
                                                .insert(WF_MODAL_FLAG_CATEGORY_OPEN.into(), false);
                                            cx.notify();
                                        })),
                                    ),
                                ),
                        )
                    })
                    .child(composer_body_el)
                    .child(advanced_drawer),
            );

        let footer = h_dir()
            .id("wf-editor-modal-footer")
            .w_full()
            .flex_shrink_0()
            .px(px(16.0))
            .py(px(10.0))
            .border_t_1()
            .border_color(pal.divider)
            .bg(pal.surface_elevated)
            .items_center()
            .justify_end()
            .gap(px(8.0))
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
                    this.ui_values.insert("wf_draft_steps".into(), json!([]));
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
        // 1280x800 视口，弹窗 720x672：最大允许水平偏移 (1280-720)/2 - 12 = 268，垂直 (800-672)/2 - 12 = 52
        assert_eq!(
            clamp_workflow_modal_offset(50.0, -20.0, 1280.0, 800.0, 720.0, 672.0),
            (50.0, -20.0)
        );
        assert_eq!(
            clamp_workflow_modal_offset(999.0, -999.0, 1280.0, 800.0, 720.0, 672.0),
            (268.0, -52.0)
        );
        assert_eq!(
            clamp_workflow_modal_offset(-500.0, 300.0, 1280.0, 800.0, 720.0, 672.0),
            (-268.0, 52.0)
        );
        // 弹窗尺寸接近或超过视口时强制夹紧归零，绝不跑出屏幕
        assert_eq!(
            clamp_workflow_modal_offset(120.0, 80.0, 720.0, 680.0, 720.0, 680.0),
            (0.0, 0.0)
        );
        assert_eq!(
            clamp_workflow_modal_offset(-40.0, 40.0, 600.0, 500.0, 720.0, 680.0),
            (0.0, 0.0)
        );
    }

    #[test]
    fn clamp_workflow_modal_offset_handles_negative_zero_and_non_finite_bounds() {
        assert_eq!(
            clamp_workflow_modal_offset(100.0, 100.0, -1280.0, 800.0, 720.0, 600.0),
            (0.0, 0.0)
        );
        assert_eq!(
            clamp_workflow_modal_offset(100.0, 100.0, 1280.0, 0.0, 720.0, 600.0),
            (0.0, 0.0)
        );
        assert_eq!(
            clamp_workflow_modal_offset(100.0, 100.0, 1280.0, 800.0, -10.0, 600.0),
            (0.0, 0.0)
        );
        assert_eq!(
            clamp_workflow_modal_offset(100.0, 100.0, 1280.0, 800.0, 720.0, -50.0),
            (0.0, 0.0)
        );
        assert_eq!(
            clamp_workflow_modal_offset(f32::NAN, f32::INFINITY, 1280.0, 800.0, 720.0, 600.0),
            (0.0, 0.0)
        );
        assert_eq!(
            clamp_workflow_modal_offset(30.0, 20.0, f32::NAN, 800.0, 720.0, 600.0),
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
    fn compute_workflow_modal_size_respects_92vw_720px_and_84vh_caps() {
        // 大屏 1440x900：宽封顶 720px，高 900 * 0.84 = 756px
        let (w, h) = compute_workflow_modal_size(1440.0, 900.0);
        assert!((w - 720.0).abs() < 0.01);
        assert!((h - 756.0).abs() < 0.01);

        // 中屏 800x600：800 * 0.92 = 736 仍受 720px 优雅上限收束，高 600 * 0.84 = 504px
        let (w2, h2) = compute_workflow_modal_size(800.0, 600.0);
        assert!((w2 - 720.0).abs() < 0.01);
        assert!((h2 - 504.0).abs() < 0.01);

        // 窄屏 640x600：640 * 0.92 = 588.8px
        let (w3, h3) = compute_workflow_modal_size(640.0, 600.0);
        assert!((w3 - 588.8).abs() < 0.01);
        assert!((h3 - 504.0).abs() < 0.01);

        // 非法负尺寸安全兜底
        assert_eq!(compute_workflow_modal_size(-100.0, 0.0), (320.0, 320.0));
    }

    #[test]
    fn low_cognitive_load_defaults_collapse_templates_picker_category_and_advanced() {
        let mut ui_flags = HashMap::new();
        let mut ui_strings = HashMap::new();

        // 初始空映射：模板条、进阶抽屉、分组条与步骤选择器全部默认收起
        assert_eq!(
            read_workflow_modal_disclosure_flags(&ui_flags, &ui_strings),
            (false, false, false, PickerMode::Closed)
        );

        // 模拟脏展开态与非零偏移后调用统一复位
        ui_flags.insert(WF_MODAL_FLAG_TEMPLATES_OPEN.into(), true);
        ui_flags.insert(WF_MODAL_FLAG_ADVANCED_OPEN.into(), true);
        ui_flags.insert(WF_MODAL_FLAG_CATEGORY_OPEN.into(), true);
        ui_flags.insert("wf_picker_show_all".into(), true);
        ui_strings.insert("wf_picker_mode".into(), PickerMode::Append.encode());
        ui_strings.insert("wf_picker_query".into(), "json".into());
        ui_strings.insert(WF_MODAL_KEY_OFFSET_X.into(), "88.0".into());
        ui_strings.insert(WF_MODAL_KEY_OFFSET_Y.into(), "-24.0".into());

        reset_workflow_modal_disclosure_state(&mut ui_flags, &mut ui_strings);

        assert_eq!(
            read_workflow_modal_disclosure_flags(&ui_flags, &ui_strings),
            (false, false, false, PickerMode::Closed)
        );
        assert_eq!(ui_flags.get("wf_picker_show_all"), Some(&false));
        assert_eq!(ui_strings.get("wf_picker_query").map(String::as_str), Some(""));
        assert_eq!(parse_modal_offset_pair(&ui_strings), (0.0, 0.0));
    }

    #[test]
    fn build_workflow_advanced_summary_reflects_drag_desc_and_blacklist() {
        assert_eq!(
            build_workflow_advanced_summary("selected_text", "", "", 0),
            ""
        );
        // 非 region_capture 场景自动忽略拖框与排除应用，仅回显描述
        let text_sum = build_workflow_advanced_summary("selected_text", "alt+left", "净化并翻译", 2);
        assert!(!text_sum.is_empty());
        assert!(!text_sum.contains("Alt"));
        assert!(!text_sum.contains('2'));

        // region_capture 场景回显拖框、排除数量与描述
        let reg_sum = build_workflow_advanced_summary("region_capture", "alt+left", "一键识字", 3);
        assert!(reg_sum.contains("Alt"));
        assert!(reg_sum.contains('3'));
        assert!(reg_sum.contains(" · "));

        // 仅配拖框未配排除和描述时不出现多余分隔点
        let drag_only = build_workflow_advanced_summary("region_capture", "middle", "   ", 0);
        assert!(!drag_only.is_empty());
        assert!(!drag_only.contains(" · "));
    }

    #[test]
    fn workflow_modal_icons_are_statically_embedded() {
        use gpui_kit::AssetSource as _;
        for icon in [
            "grip-vertical",
            "zap",
            "sparkles",
            "folder",
            "chevron-down",
            "chevron-up",
            "chevron-right",
            "chevron-left",
            "sliders-horizontal",
            "plus",
            "repeat",
            "arrow-up",
            "arrow-down",
            "trash-2",
            "circle-alert",
            "rotate-ccw",
            "x",
            "check",
            "crosshair",
            "search",
        ] {
            let path = crate::assets_icons::t3k_icon_path(icon);
            let loaded = crate::assets_icons::Tools3000Assets
                .load(path.as_ref())
                .expect("load icon ok");
            assert!(
                loaded.is_some(),
                "missing embedded svg for modal icon {icon} -> {path}"
            );
        }
    }
}
