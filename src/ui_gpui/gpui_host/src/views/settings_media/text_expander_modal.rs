// ─────────────────────────────────────────────────────────────────────────────
// settings_media/text_expander_modal.rs — 快捷短语新建/编辑居中可拖拽悬浮弹窗
//
// 职责：
//   1. 居中可拖动悬浮模态窗（min(92vw, 760px) × 86vh），严格边界夹紧与双击顶栏回中，
//      彻底保留底层短语列表当前滚动位置；
//   2. 100% 完整承载全部规则编辑能力（触发词、备注标签、精确/通配符/正则匹配模式、
//      固定文本/Lua 5.5/外部脚本内容模式、4 项触发属性、蓝色光标实时预览、30 项动态宏
//      一键插入、轻量沙箱试跑测试、启用开关、保存/取消）；
//   3. 严格 5 材质 `pal.overlay_bg` 实体不透明、RTL `h_dir` 镜像、外层相对定位与内层
//      `.overflow_y_scrollbar()` 物理分层（符合架构 Rule 5）。
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::{
    AnyElement, Entity, KeyDownEvent, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
};

use super::text_expander::{
    build_te_rule_payload, encode_te_scope_apps_draft, expand_text_expander_preview,
    expand_text_expander_preview_with_args, normalize_te_scope_mode, parse_te_scope_apps_str,
    te_ext_template_code, te_friendly_rule_error, te_lua_template_code, te_offline_wildcard_match,
};
use super::*;

const TE_MODAL_MAX_WIDTH: f32 = 760.0;
const TE_MODAL_WIDTH_RATIO: f32 = 0.92;
const TE_MODAL_HEIGHT_RATIO: f32 = 0.86;
const TE_MODAL_EDGE_MARGIN: f32 = 12.0;

const TE_MODAL_KEY_OFFSET_X: &str = "te_modal_offset_x";
const TE_MODAL_KEY_OFFSET_Y: &str = "te_modal_offset_y";
const TE_MODAL_KEY_DRAG_ORIGIN: &str = "te_modal_drag_origin";

/// 根据当前视口尺寸计算快捷短语编辑弹窗的宽度 `min(92vw, 760px)` 与最大高度 `86vh`
pub(crate) fn compute_text_expander_modal_size(viewport_w: f32, viewport_h: f32) -> (f32, f32) {
    if !viewport_w.is_finite()
        || !viewport_h.is_finite()
        || viewport_w <= 0.0
        || viewport_h <= 0.0
    {
        return (320.0, 320.0);
    }
    let safe_w = (viewport_w - TE_MODAL_EDGE_MARGIN * 2.0)
        .max(320.0)
        .min(viewport_w);
    let safe_h = (viewport_h - TE_MODAL_EDGE_MARGIN * 2.0)
        .max(320.0)
        .min(viewport_h);
    let modal_w = (viewport_w * TE_MODAL_WIDTH_RATIO)
        .min(TE_MODAL_MAX_WIDTH)
        .min(safe_w);
    let modal_max_h = (viewport_h * TE_MODAL_HEIGHT_RATIO).min(safe_h);
    (modal_w, modal_max_h)
}

/// 将快捷短语弹窗拖动偏移量严格夹紧在可视区域边界内，防止拖出窗口；对非正/非有限尺寸安全归零
pub(crate) fn clamp_text_expander_modal_offset(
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
    let max_dx = ((viewport_w - modal_w) * 0.5 - TE_MODAL_EDGE_MARGIN).max(0.0);
    let max_dy = ((viewport_h - modal_h) * 0.5 - TE_MODAL_EDGE_MARGIN).max(0.0);
    (safe_dx.clamp(-max_dx, max_dx), safe_dy.clamp(-max_dy, max_dy))
}

fn encode_te_drag_origin(start_x: f32, start_y: f32, base_dx: f32, base_dy: f32) -> String {
    format!("{start_x:.2},{start_y:.2},{base_dx:.2},{base_dy:.2}")
}

fn decode_te_drag_origin(raw: &str) -> Option<(f32, f32, f32, f32)> {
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

fn parse_te_modal_offset_pair(ui_strings: &HashMap<String, String>) -> (f32, f32) {
    let dx = ui_strings
        .get(TE_MODAL_KEY_OFFSET_X)
        .and_then(|s| s.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(0.0);
    let dy = ui_strings
        .get(TE_MODAL_KEY_OFFSET_Y)
        .and_then(|s| s.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(0.0);
    (dx, dy)
}

fn reset_te_modal_offset_map(ui_strings: &mut HashMap<String, String>) {
    ui_strings.remove(TE_MODAL_KEY_DRAG_ORIGIN);
    ui_strings.insert(TE_MODAL_KEY_OFFSET_X.into(), "0".into());
    ui_strings.insert(TE_MODAL_KEY_OFFSET_Y.into(), "0".into());
}

/// 快捷短语编辑器共享输入控件句柄集合（列表页触发与浮层弹窗单一事实源共用）
pub(super) struct TeEditorInputs {
    pub(super) body_area: Entity<gpui_kit::component::input::TextareaState>,
    pub(super) lua_area: Entity<gpui_kit::component::input::TextareaState>,
    pub(super) ext_code_area: Entity<gpui_kit::component::input::TextareaState>,
    pub(super) ext_interp_inp: Entity<InputState>,
    pub(super) ext_timeout_inp: Entity<InputState>,
    pub(super) test_sample_inp: Entity<InputState>,
    pub(super) scope_app_inp: Entity<InputState>,
}

impl SettingsAppView {
    /// 获取或创建快捷短语编辑器全套输入/文本域控件（热切语言 placeholder 统一由底层工厂同步）
    pub(super) fn te_editor_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> TeEditorInputs {
        let body_area = self.get_or_create_textarea(
            "te-body-area",
            &i18n::t_or_str(
                "",
                "输入展开后的多行正文，支持点击下方内置动态宏与格式函数一键插入...",
                "Enter multi-line expansion text; click dynamic macros & format functions below to insert...",
            ),
            3,
            8,
            window,
            cx,
        );
        let lua_area = self.get_or_create_textarea(
            "te-lua-area",
            &i18n::t_or_str(
                "",
                "输入 Lua 5.5 脚本（可用 trigger / args[1..N] / clipboard，用 return 返回替换文本，支持 {cursor}）...",
                "Enter Lua 5.5 script (trigger / args[1..N] / clipboard available; return output text, supports {cursor})...",
            ),
            4,
            10,
            window,
            cx,
        );
        let ext_code_area = self.get_or_create_textarea(
            "te-ext-code-area",
            &i18n::t_or_str(
                "",
                "输入外部脚本代码（stdin 为完整触发串，环境变量 TOOLS3000_ARG1..N / TOOLS3000_CLIPBOARD，stdout 为替换文本）...",
                "Enter script code (stdin=matched trigger, env TOOLS3000_ARG1..N / TOOLS3000_CLIPBOARD, stdout=replacement)...",
            ),
            4,
            10,
            window,
            cx,
        );
        let ext_interp_inp = self.get_or_create_input(
            "te-ext-interp-inp",
            &i18n::t_or_str(
                "",
                "自定义解释器路径（可选，留空自动探测）",
                "Custom interpreter path (optional, auto-detected)",
            ),
            window,
            cx,
        );
        let ext_timeout_inp = self.get_or_create_input(
            "te-ext-timeout-inp",
            &i18n::t_or_str(
                "",
                "超时 ms（默认 3000，范围 500~10000）",
                "Timeout ms (default 3000, range 500..10000)",
            ),
            window,
            cx,
        );
        let test_sample_inp = self.get_or_create_input(
            "te-test-sample-inp",
            &i18n::t_or_str(
                "",
                "输入试跑示例（如 date-7）...",
                "Enter sample input (e.g. date-7)...",
            ),
            window,
            cx,
        );
        let scope_app_inp = self.get_or_create_input(
            "te-scope-app-inp",
            &i18n::tr_zh_str("输入进程名（如 wechat.exe、code.exe）..."),
            window,
            cx,
        );
        TeEditorInputs {
            body_area,
            lua_area,
            ext_code_area,
            ext_interp_inp,
            ext_timeout_inp,
            test_sample_inp,
            scope_app_inp,
        }
    }

    /// 重置快捷短语编辑弹窗至居中位置并终止活跃拖动
    pub(super) fn reset_text_expander_modal_position(&mut self) {
        reset_te_modal_offset_map(&mut self.ui_strings);
    }

    /// 优雅关闭快捷短语编辑弹窗（清理草稿编辑 ID、试跑回显与拖动位置，绝不改变底层短语列表滚动位置）
    pub(crate) fn close_text_expander_modal(&mut self, cx: &mut Context<Self>) {
        self.media_todo.te_form_open = false;
        self.media_todo.te_editing_id = None;
        self.ui_strings.remove("te_test_result_json");
        self.ui_flags.insert("te_test_running".into(), false);
        self.reset_text_expander_modal_position();
        cx.notify();
    }

    /// 渲染「新建 / 编辑快捷短语」居中可拖拽悬浮弹窗（由 `settings_view.rs` 顶层视口挂载，
    /// 独立于页面滚动容器，保留用户浏览大量短语时的精确滚动位置）
    pub(crate) fn render_text_expander_editor_modal(
        &mut self,
        pal: GpuiPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.media_todo.te_form_open || self.active_page != "text_expander" {
            return None;
        }

        // 消费窗口拾取器 / 屏幕准星抓窗回传 (`picked_app:te_rule_scope_app`)，去重追加至当前规则作用域草稿列表
        if let Some(proc_raw) = self.ui_strings.remove("picked_app:te_rule_scope_app") {
            let incoming = parse_te_scope_apps_str(&proc_raw);
            if !incoming.is_empty() {
                let mut cur = parse_te_scope_apps_str(
                    self.ui_strings
                        .get("te_draft_scope_apps")
                        .map(String::as_str)
                        .unwrap_or(""),
                );
                let mut added_list = Vec::new();
                for p in incoming {
                    if !cur.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
                        cur.push(p.clone());
                        added_list.push(p);
                    }
                }
                self.ui_strings
                    .insert("te_draft_scope_apps".into(), encode_te_scope_apps_draft(&cur));
                if normalize_te_scope_mode(
                    self.ui_strings
                        .get("te_draft_scope_mode")
                        .map(|s| Value::String(s.clone()))
                        .as_ref(),
                ) == "all"
                {
                    self.ui_strings
                        .insert("te_draft_scope_mode".into(), "whitelist".into());
                }
                if !added_list.is_empty() {
                    let joined = added_list.join(", ");
                    self.toast_text = Some((
                        i18n::tr_zh_fmt_str("已添加生效应用：{{apps}}", &[("apps", joined.as_str())]),
                        false,
                    ));
                }
            }
        }

        let vp = window.viewport_size();
        let vp_w = f32::from(vp.width);
        let vp_h = f32::from(vp.height);
        let (modal_w, modal_max_h) = compute_text_expander_modal_size(vp_w, vp_h);
        let modal_is_narrow = modal_w < 580.0;

        let (raw_dx, raw_dy) = parse_te_modal_offset_pair(&self.ui_strings);
        let (clamped_dx, clamped_dy) =
            clamp_text_expander_modal_offset(raw_dx, raw_dy, vp_w, vp_h, modal_w, modal_max_h);
        let is_dragging = self.ui_strings.contains_key(TE_MODAL_KEY_DRAG_ORIGIN);
        let is_offset = clamped_dx.abs() > 1.0 || clamped_dy.abs() > 1.0;

        let TeEditorInputs {
            body_area,
            lua_area,
            ext_code_area,
            ext_interp_inp,
            ext_timeout_inp,
            test_sample_inp,
            scope_app_inp,
        } = self.te_editor_inputs(window, cx);
        let trig_inp = self.ensure_lazy_input(LazyInputSlot::TeTrigger, window, cx);
        let lbl_inp = self.ensure_lazy_input(LazyInputSlot::TeLabel, window, cx);

        let is_simple_mode = matches!(self.view_mode, SettingsViewMode::Simple);
        let is_editing = self.media_todo.te_editing_id.is_some();
        let draft_mode = self
            .ui_strings
            .get("te_draft_mode")
            .filter(|s| matches!(s.as_str(), "immediate" | "delimiter"))
            .cloned()
            .unwrap_or_else(|| "immediate".to_string());
        let draft_match_mode = self
            .ui_strings
            .get("te_draft_match_mode")
            .filter(|s| matches!(s.as_str(), "exact" | "wildcard" | "regex"))
            .cloned()
            .unwrap_or_else(|| "exact".to_string());
        let draft_content_mode = self
            .ui_strings
            .get("te_draft_content_mode")
            .filter(|s| matches!(s.as_str(), "text" | "lua" | "external_script"))
            .cloned()
            .unwrap_or_else(|| "text".to_string());
        let draft_ext_lang = self
            .ui_strings
            .get("te_draft_ext_lang")
            .filter(|s| matches!(s.as_str(), "powershell" | "python" | "node" | "ahk"))
            .cloned()
            .unwrap_or_else(|| "powershell".to_string());
        let draft_scope_mode = normalize_te_scope_mode(
            self.ui_strings
                .get("te_draft_scope_mode")
                .map(|s| Value::String(s.clone()))
                .as_ref(),
        )
        .to_string();
        let draft_scope_apps = parse_te_scope_apps_str(
            self.ui_strings
                .get("te_draft_scope_apps")
                .map(String::as_str)
                .unwrap_or(""),
        );
        let test_running = self
            .ui_flags
            .get("te_test_running")
            .copied()
            .unwrap_or(false);
        let test_result_val: Option<Value> = self
            .ui_strings
            .get("te_test_result_json")
            .and_then(|raw| serde_json::from_str::<Value>(raw).ok());
        let draft_keep_delim = self
            .ui_flags
            .get("te_draft_keep_delim")
            .copied()
            .unwrap_or(true);
        let draft_case_sens = self
            .ui_flags
            .get("te_draft_case_sens")
            .copied()
            .unwrap_or(false);
        let draft_fw_sens = self
            .ui_flags
            .get("te_draft_fw_sens")
            .copied()
            .unwrap_or(false);
        let draft_enabled = self
            .ui_flags
            .get("te_draft_enabled")
            .copied()
            .unwrap_or(true);
        let macros_collapsed = self
            .ui_flags
            .get("te_macros_collapsed")
            .copied()
            .unwrap_or(is_simple_mode);

        let live_body_val = body_area.read(cx).value().to_string();
        let (prev_before, prev_has_cursor, prev_after) =
            expand_text_expander_preview(&live_body_val);
        let macro_groups = tools3000_settings_model::TEXT_EXPANDER_MACRO_GROUPS;

        let cur_mode_save = draft_mode.clone();
        let cur_match_save = draft_match_mode.clone();
        let cur_content_save = draft_content_mode.clone();
        let cur_ext_lang_save = draft_ext_lang.clone();
        let cur_scope_save = draft_scope_mode.clone();
        let cur_scope_apps_save = draft_scope_apps.clone();
        let cur_mode_test = draft_mode.clone();
        let cur_match_test = draft_match_mode.clone();
        let cur_content_test = draft_content_mode.clone();
        let cur_ext_lang_test = draft_ext_lang.clone();
        let cur_scope_test = draft_scope_mode.clone();
        let cur_scope_apps_test = draft_scope_apps.clone();
        let body_for_save = body_area.clone();
        let body_for_macros = body_area.clone();
        let body_for_test = body_area.clone();
        let lua_for_test = lua_area.clone();
        let lua_for_save = lua_area.clone();
        let ext_for_test = ext_code_area.clone();
        let ext_for_save = ext_code_area.clone();
        let interp_for_test = ext_interp_inp.clone();
        let interp_for_save = ext_interp_inp.clone();
        let timeout_for_test = ext_timeout_inp.clone();
        let timeout_for_save = ext_timeout_inp.clone();
        let sample_for_test = test_sample_inp.clone();
        let sample_for_lua_tpl = test_sample_inp.clone();
        let sample_for_ext_tpl = test_sample_inp.clone();
        let scope_inp_for_add = scope_app_inp.clone();
        let scope_inp_for_test = scope_app_inp.clone();
        let scope_inp_for_save = scope_app_inp.clone();
        let scope_apps_for_chips = draft_scope_apps.clone();

        let header_drag_tip = i18n::t_or(
            "workflows.modal_drag_hint",
            "拖动顶栏可移动窗口 · 双击顶栏回中",
            "Drag header to move · Double-click header to recenter",
        );

        let header = h_dir()
            .id("te-editor-modal-header")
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
                        this.reset_text_expander_modal_position();
                        cx.notify();
                        return;
                    }
                    let mx = f32::from(ev.position.x);
                    let my = f32::from(ev.position.y);
                    this.ui_strings.insert(
                        TE_MODAL_KEY_DRAG_ORIGIN.into(),
                        encode_te_drag_origin(mx, my, clamped_dx, clamped_dy),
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
                            .child(lucide_svg("file-text", 13.5).text_color(pal.accent_text)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(if is_editing {
                                i18n::t_or("", "编辑快捷短语", "Edit Snippet")
                            } else {
                                i18n::tr_zh("新建快捷短语")
                            }),
                    )
                    .child(status_pill(
                        if draft_enabled {
                            pal.success
                        } else {
                            pal.text_muted
                        },
                        if draft_enabled {
                            i18n::tr_zh("已启用")
                        } else {
                            i18n::tr_zh("已暂停")
                        },
                        pal,
                    )),
            )
            .child(
                h_dir()
                    .flex_shrink_0()
                    .gap(px(5.0))
                    .items_center()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .when(is_offset, |r| {
                        r.child(
                            icon_button(
                                "te-modal-recenter",
                                "rotate-ccw",
                                i18n::t_or(
                                    "workflows.modal_recenter_tip",
                                    "恢复居中位置",
                                    "Recenter dialog",
                                ),
                                28.0,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reset_text_expander_modal_position();
                                cx.notify();
                            })),
                        )
                    })
                    .child(
                        icon_button(
                            "te-modal-close",
                            "x",
                            i18n::t_or("workflows.modal_close_tip", "关闭 (Esc)", "Close (Esc)"),
                            28.0,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.close_text_expander_modal(cx);
                        })),
                    ),
            );

        let body = div()
            .id("te-editor-modal-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .p(px(16.0))
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(px(12.0))
                    // 触发词 + 标签
                    .child(
                        div()
                            .flex()
                            .when(modal_is_narrow, |d| d.flex_col())
                            .when(!modal_is_narrow, |d| d.flex_row_dir())
                            .gap(px(10.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(t3k_input(&trig_inp, BTN_H_STANDARD).cleanable(true)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(t3k_input(&lbl_inp, BTN_H_STANDARD).cleanable(true)),
                            ),
                    )
                    // 匹配方式 + 内容类型分段选择（#426：通配符/正则动态匹配 + Lua/外部脚本）
                    .child(
                        h_dir()
                            .gap(px(10.0))
                            .flex_wrap()
                            .items_center()
                            .child(
                                segmented_track(pal)
                                    .child(
                                        segmented_item(
                                            "te-mm-exact",
                                            i18n::t_or_str("", "精确短语", "Exact"),
                                            draft_match_mode == "exact",
                                            25.0,
                                            pal,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.ui_strings
                                                .insert("te_draft_match_mode".into(), "exact".into());
                                            this.ui_strings.remove("te_test_result_json");
                                            cx.notify();
                                        })),
                                    )
                                    .child(
                                        segmented_item(
                                            "te-mm-wild",
                                            i18n::t_or_str("", "通配符 (*)", "Wildcard (*)"),
                                            draft_match_mode == "wildcard",
                                            25.0,
                                            pal,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.ui_strings.insert(
                                                "te_draft_match_mode".into(),
                                                "wildcard".into(),
                                            );
                                            if this
                                                .ui_strings
                                                .get("te_draft_mode")
                                                .map(String::as_str)
                                                .unwrap_or("immediate")
                                                == "immediate"
                                            {
                                                this.ui_strings.insert(
                                                    "te_draft_mode".into(),
                                                    "delimiter".into(),
                                                );
                                            }
                                            this.ui_strings.remove("te_test_result_json");
                                            cx.notify();
                                        })),
                                    )
                                    .child(
                                        segmented_item(
                                            "te-mm-regex",
                                            i18n::t_or_str("", "正则表达式", "Regex"),
                                            draft_match_mode == "regex",
                                            25.0,
                                            pal,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.ui_strings
                                                .insert("te_draft_match_mode".into(), "regex".into());
                                            if this
                                                .ui_strings
                                                .get("te_draft_mode")
                                                .map(String::as_str)
                                                .unwrap_or("immediate")
                                                == "immediate"
                                            {
                                                this.ui_strings.insert(
                                                    "te_draft_mode".into(),
                                                    "delimiter".into(),
                                                );
                                            }
                                            this.ui_strings.remove("te_test_result_json");
                                            cx.notify();
                                        })),
                                    ),
                            )
                            .child(
                                segmented_track(pal)
                                    .child(
                                        segmented_item(
                                            "te-cm-text",
                                            i18n::t_or_str("", "固定/变量文本", "Text / Macros"),
                                            draft_content_mode == "text",
                                            25.0,
                                            pal,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.ui_strings.insert(
                                                "te_draft_content_mode".into(),
                                                "text".into(),
                                            );
                                            this.ui_strings.remove("te_test_result_json");
                                            cx.notify();
                                        })),
                                    )
                                    .child(
                                        segmented_item(
                                            "te-cm-lua",
                                            i18n::t_or_str("", "Lua 脚本 (极速)", "Lua Script (Fast)"),
                                            draft_content_mode == "lua",
                                            25.0,
                                            pal,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.ui_strings.insert(
                                                "te_draft_content_mode".into(),
                                                "lua".into(),
                                            );
                                            this.ui_strings.remove("te_test_result_json");
                                            cx.notify();
                                        })),
                                    )
                                    .child(
                                        segmented_item(
                                            "te-cm-ext",
                                            i18n::t_or_str("", "外部脚本", "External Script"),
                                            draft_content_mode == "external_script",
                                            25.0,
                                            pal,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.ui_strings.insert(
                                                "te_draft_content_mode".into(),
                                                "external_script".into(),
                                            );
                                            this.ui_strings.remove("te_test_result_json");
                                            cx.notify();
                                        })),
                                    ),
                            ),
                    )
                    .when(draft_match_mode != "exact", |c| {
                        c.child(
                            h_dir()
                                .gap(px(6.0))
                                .items_center()
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .child(lucide_svg("info", 13.5).text_color(pal.accent_text))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_start_dir()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(if draft_match_mode == "wildcard" {
                                            i18n::t_or_str(
                                                "",
                                                "通配符示例：date-*（* 匹配非空参数，? 匹配单字符）；推荐「边界键触发（空格/Tab/回车）」防止打 date-15 时抢跑展开 date-1。",
                                                "Wildcard e.g. date-* (* matches non-space arg, ? matches 1 char); delimiter trigger recommended to avoid premature expansion on date-15.",
                                            )
                                        } else {
                                            i18n::t_or_str(
                                                "",
                                                "正则示例：date-(\\d+)（锚定输入末尾，括号捕获组为 arg1..N）；推荐「边界键触发（空格/Tab/回车）」防抢跑。",
                                                "Regex e.g. date-(\\d+) (anchored at input tail, capture groups -> arg1..N); delimiter trigger recommended to avoid premature expansion.",
                                            )
                                        }),
                                ),
                        )
                    })
                    // 4 项触发与匹配属性（mode / keepDelimiter / caseSensitive / fullwidthSensitive）
                    .child(
                        h_dir()
                            .gap(px(10.0))
                            .flex_wrap()
                            .items_center()
                            .child(
                                segmented_track(pal)
                                    .child(
                                        segmented_item(
                                            "te-mode-imm",
                                            i18n::tr_zh_str("立即展开 (Instant)"),
                                            draft_mode == "immediate",
                                            25.0,
                                            pal,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.ui_strings
                                                .insert("te_draft_mode".into(), "immediate".into());
                                            cx.notify();
                                        })),
                                    )
                                    .child(
                                        segmented_item(
                                            "te-mode-del",
                                            i18n::tr_zh_str("边界键触发 (空格/回车/Tab)"),
                                            draft_mode == "delimiter",
                                            25.0,
                                            pal,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.ui_strings
                                                .insert("te_draft_mode".into(), "delimiter".into());
                                            cx.notify();
                                        })),
                                    ),
                            )
                            .when(draft_mode == "delimiter", |r| {
                                r.child(
                                    crate::ui_primitives::neutral_checkbox_tile(
                                        "te-opt-keep-delim",
                                        i18n::tr_zh("保留触发边界键"),
                                        draft_keep_delim,
                                        false,
                                        pal,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.ui_flags.insert(
                                            "te_draft_keep_delim".into(),
                                            !draft_keep_delim,
                                        );
                                        cx.notify();
                                    })),
                                )
                            })
                            .child(
                                crate::ui_primitives::neutral_checkbox_tile(
                                    "te-opt-case",
                                    i18n::tr_zh("区分大小写 (Aa)"),
                                    draft_case_sens,
                                    false,
                                    pal,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.ui_flags
                                        .insert("te_draft_case_sens".into(), !draft_case_sens);
                                    cx.notify();
                                })),
                            )
                            .child(
                                crate::ui_primitives::neutral_checkbox_tile(
                                    "te-opt-fw",
                                    i18n::tr_zh("区分全半角"),
                                    draft_fw_sens,
                                    false,
                                    pal,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.ui_flags
                                        .insert("te_draft_fw_sens".into(), !draft_fw_sens);
                                    cx.notify();
                                })),
                            ),
                    )
                    // 生效应用范围（与键鼠映射 100% 视觉同构：全部应用 / 仅指定应用 / 排除指定应用 + 抓窗 + 运行中应用）
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .p(px(11.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(if draft_scope_mode == "whitelist" {
                                pal.accent_border
                            } else {
                                pal.border_hairline
                            })
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(8.0))
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .child(
                                        h_dir()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(
                                                lucide_svg("app-window", 13.5)
                                                    .text_color(pal.accent_text),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::tr_zh("生效应用范围")),
                                            ),
                                    )
                                    .child(
                                        segmented_track(pal)
                                            .child(
                                                segmented_item(
                                                    "te-scope-all",
                                                    i18n::tr_zh_str("全部应用"),
                                                    draft_scope_mode == "all",
                                                    24.0,
                                                    pal,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.ui_strings.insert(
                                                        "te_draft_scope_mode".into(),
                                                        "all".into(),
                                                    );
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                segmented_item(
                                                    "te-scope-whitelist",
                                                    i18n::tr_zh_str("仅指定应用"),
                                                    draft_scope_mode == "whitelist",
                                                    24.0,
                                                    pal,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.ui_strings.insert(
                                                        "te_draft_scope_mode".into(),
                                                        "whitelist".into(),
                                                    );
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                segmented_item(
                                                    "te-scope-blacklist",
                                                    i18n::tr_zh_str("排除指定应用"),
                                                    draft_scope_mode == "blacklist",
                                                    24.0,
                                                    pal,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.ui_strings.insert(
                                                        "te_draft_scope_mode".into(),
                                                        "blacklist".into(),
                                                    );
                                                    cx.notify();
                                                })),
                                            ),
                                    ),
                            )
                            .when(draft_scope_mode != "all", |sc| {
                                let is_whitelist = draft_scope_mode == "whitelist";
                                let cur_apps_for_add = scope_apps_for_chips.clone();
                                let cur_apps_for_rm = scope_apps_for_chips.clone();
                                sc.child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(6.0))
                                        .flex_wrap()
                                        .items_center()
                                        .child(
                                            div().flex_1().min_w(px(190.0)).child(
                                                t3k_input(&scope_app_inp, BTN_H_COMPACT)
                                                    .cleanable(true),
                                            ),
                                        )
                                        .child(
                                            std_button(
                                                "te-scope-add-app",
                                                i18n::tr_zh_str("添加"),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .flex_shrink_0()
                                            .icon(t3k_btn_icon("plus"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let raw =
                                                    scope_inp_for_add.read(cx).value().to_string();
                                                let incoming = parse_te_scope_apps_str(&raw);
                                                if incoming.is_empty() {
                                                    this.toast_text = Some((
                                                        te_friendly_rule_error("empty_scope_apps"),
                                                        true,
                                                    ));
                                                    cx.notify();
                                                    return;
                                                }
                                                let mut next = cur_apps_for_add.clone();
                                                let mut added = Vec::new();
                                                for p in incoming {
                                                    if !next
                                                        .iter()
                                                        .any(|x| x.eq_ignore_ascii_case(&p))
                                                    {
                                                        next.push(p.clone());
                                                        added.push(p);
                                                    }
                                                }
                                                this.ui_strings.insert(
                                                    "te_draft_scope_apps".into(),
                                                    encode_te_scope_apps_draft(&next),
                                                );
                                                scope_inp_for_add
                                                    .update(cx, |s, cx| s.set_value("", window, cx));
                                                if added.is_empty() {
                                                    this.toast_text = Some((
                                                        i18n::tr_zh_str("这些应用已在列表中"),
                                                        false,
                                                    ));
                                                } else {
                                                    let joined = added.join(", ");
                                                    this.toast_text = Some((
                                                        i18n::tr_zh_fmt_str(
                                                            "已添加生效应用：{{apps}}",
                                                            &[("apps", joined.as_str())],
                                                        ),
                                                        false,
                                                    ));
                                                }
                                                cx.notify();
                                            })),
                                        )
                                        .child(
                                            std_button(
                                                "te-scope-pick-win",
                                                i18n::tr_zh_str("从运行中应用选择"),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .flex_shrink_0()
                                            .icon(t3k_btn_icon("app-window"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.open_window_picker_modal(
                                                    "te_rule_scope_app",
                                                    i18n::tr_zh_str("选择规则生效应用"),
                                                    cx,
                                                );
                                            })),
                                        )
                                        .child(
                                            std_button(
                                                "te-scope-screen-pick",
                                                i18n::tr_zh_str("屏幕准星抓窗"),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .flex_shrink_0()
                                            .icon(t3k_btn_icon("crosshair"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.start_native_screen_window_pick(
                                                    "te_rule_scope_app",
                                                    cx,
                                                );
                                            })),
                                        ),
                                )
                                .child(if scope_apps_for_chips.is_empty() {
                                    div()
                                        .text_start_dir()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh(
                                            "暂未添加应用；可手动输入 .exe 进程名、从运行中应用挑选，或使用屏幕准星抓窗。",
                                        ))
                                        .into_any_element()
                                } else {
                                    h_dir()
                                        .gap(px(6.0))
                                        .flex_wrap()
                                        .children(scope_apps_for_chips.into_iter().enumerate().map(
                                            |(ai, proc_name)| {
                                                let rm_name = proc_name.clone();
                                                let all_apps = cur_apps_for_rm.clone();
                                                let icon_el = app_icon_badge(
                                                    get_cached_process_icon(&proc_name),
                                                    if is_whitelist {
                                                        "app-window"
                                                    } else {
                                                        "shield"
                                                    },
                                                    15.0,
                                                    if is_whitelist {
                                                        pal.accent_text
                                                    } else {
                                                        pal.text_muted
                                                    },
                                                );
                                                removable_entity_chip_with_icon(
                                                    SharedString::from(format!(
                                                        "te-scope-rm-{ai}"
                                                    )),
                                                    icon_el,
                                                    proc_name,
                                                    i18n::tr_zh("移出应用列表"),
                                                    pal,
                                                    cx.listener(move |this, _, _window, cx| {
                                                        let next: Vec<String> = all_apps
                                                            .iter()
                                                            .filter(|x| {
                                                                !x.eq_ignore_ascii_case(&rm_name)
                                                            })
                                                            .cloned()
                                                            .collect();
                                                        this.ui_strings.insert(
                                                            "te_draft_scope_apps".into(),
                                                            encode_te_scope_apps_draft(&next),
                                                        );
                                                        cx.notify();
                                                    }),
                                                )
                                            },
                                        ))
                                        .into_any_element()
                                })
                                .child(
                                    h_dir()
                                        .gap(px(6.0))
                                        .items_center()
                                        .child(
                                            lucide_svg("info", 12.5).text_color(pal.accent_text),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(
                                                    crate::typography::TYPE_CAPTION,
                                                ))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(if is_whitelist {
                                                    i18n::tr_zh(
                                                        "白名单可为同一触发词在不同应用配置不同内容，并自动优先覆盖全局默认规则。",
                                                    )
                                                } else {
                                                    i18n::tr_zh(
                                                        "在已列出的应用中暂停本条短语；全局密码管理器等敏感应用保护始终保持最高优先级。",
                                                    )
                                                }),
                                        ),
                                )
                            }),
                    )
                    // 内容区 A：固定/变量文本编辑器 + 实时预览 + 30 项动态宏快捷插入
                    .when(draft_content_mode == "text", |col| {
                        col.child(
                            div()
                                .w_full()
                                .on_key_up(cx.listener(|_, _, _, cx| {
                                    cx.notify();
                                }))
                                .child(t3k_textarea(&body_area)),
                        )
                        .child(
                            v_flex()
                                .p(px(11.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(5.0))
                                .child(
                                    h_dir()
                                        .gap(px(6.0))
                                        .items_center()
                                        .child(lucide_svg("eye", 13.0).text_color(pal.accent_text))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(
                                                    crate::typography::TYPE_CAPTION,
                                                ))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_secondary)
                                                .child(i18n::t_or_str(
                                                    "",
                                                    "展开效果实时预览（支持 {{date±Nd}}、{{date-arg1}}、{{match}} / {{arg1}} 与 {{date:YYYY-MM-DD}}）",
                                                    "Live preview (supports {{date±Nd}}, {{date-arg1}}, {{match}} / {{arg1}} & {{date:YYYY-MM-DD}})",
                                                )),
                                        ),
                                )
                                .child(if live_body_val.is_empty() {
                                    div()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh_str(
                                            "输入展开正文或点击下方动态宏芯片，将在此实时预览展开结果与光标落点。",
                                        ))
                                        .into_any_element()
                                } else {
                                    h_dir()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(1.0))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(
                                                    crate::typography::TYPE_BODY,
                                                ))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_primary)
                                                .child(prev_before.replace('\n', " ↵ ")),
                                        )
                                        .when(prev_has_cursor, |r| {
                                            r.child(
                                                h_dir()
                                                    .mx(px(2.0))
                                                    .px(px(4.0))
                                                    .py(px(1.0))
                                                    .rounded(px(3.0))
                                                    .bg(pal.accent_soft)
                                                    .border_1()
                                                    .border_color(pal.accent)
                                                    .items_center()
                                                    .gap(px(2.0))
                                                    .child(div().w(px(2.0)).h(px(13.0)).bg(pal.accent))
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(
                                                                crate::typography::TYPE_CAPTION,
                                                            ))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(pal.accent_text)
                                                            .child(i18n::tr_zh_str("光标")),
                                                    ),
                                            )
                                        })
                                        .when(!prev_after.is_empty(), |r| {
                                            r.child(
                                                div()
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_BODY,
                                                    ))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_primary)
                                                    .child(prev_after.replace('\n', " ↵ ")),
                                            )
                                        })
                                        .into_any_element()
                                }),
                        )
                        .child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .gap(px(8.0))
                                .child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .items_center()
                                        .justify_between()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .child(
                                            h_dir()
                                                .gap(px(6.0))
                                                .items_center()
                                                .flex_wrap()
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(
                                                            crate::typography::TYPE_CAPTION,
                                                        ))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_secondary)
                                                        .child(i18n::t_or_str(
                                                            "",
                                                            "内置动态宏与格式函数（点击插入到展开正文）",
                                                            "Built-in dynamic macros & format functions (click to insert)",
                                                        )),
                                                )
                                                .when(!macros_collapsed, |r| {
                                                    r.child(
                                                        div()
                                                            .text_size(crate::typography::fpx(
                                                                crate::typography::TYPE_CAPTION,
                                                            ))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child(i18n::t_or_str(
                                                                "",
                                                                "支持偏移与函数：如 {{date+7d}} / {{date:YYYY年MM月DD日}} / {{upper:clipboard}}",
                                                                "Supports offsets & functions: e.g. {{date+7d}} / {{date:YYYY-MM-DD}} / {{upper:clipboard}}",
                                                            )),
                                                    )
                                                }),
                                        )
                                        .child(
                                            std_button(
                                                "te-macros-toggle",
                                                if macros_collapsed {
                                                    i18n::t_or_str(
                                                        "",
                                                        "展开动态宏速查",
                                                        "Expand macro reference",
                                                    )
                                                } else {
                                                    i18n::tr_zh_str("收起速查")
                                                },
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .flex_shrink_0()
                                            .icon(t3k_btn_icon(if macros_collapsed {
                                                "chevron-down"
                                            } else {
                                                "chevron-up"
                                            }))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.ui_flags.insert(
                                                    "te_macros_collapsed".into(),
                                                    !macros_collapsed,
                                                );
                                                cx.notify();
                                            })),
                                        ),
                                )
                                .when(!macros_collapsed, |col| {
                                    col.children(macro_groups.iter().enumerate().map(|(gi, gname)| {
                                        let items: Vec<_> = REAL_TEXT_EXPANDER_MACROS
                                            .iter()
                                            .filter(|m| m.group == *gname)
                                            .collect();
                                        let group_label = i18n::t_or_str(
                                            "",
                                            gname,
                                            tools3000_settings_model::text_expander_macro_group_en(
                                                gname,
                                            ),
                                        );
                                        h_dir()
                                            .gap(px(5.0))
                                            .flex_wrap()
                                            .items_center()
                                            .child(
                                                div()
                                                    .min_w(px(88.0))
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::tr_zh_fmt(
                                                        "{{group}}：",
                                                        &[("group", &group_label)],
                                                    )),
                                            )
                                            .children(items.into_iter().enumerate().map(
                                                |(mi, m)| {
                                                    let tok = m.token;
                                                    let area_ins = body_for_macros.clone();
                                                    let macro_label = i18n::t_or_str(
                                                        "",
                                                        m.label,
                                                        tools3000_settings_model::text_expander_macro_en(
                                                            m.token,
                                                        )
                                                        .0,
                                                    );
                                                    std_button(
                                                        SharedString::from(format!(
                                                            "te-rmac-{gi}-{mi}"
                                                        )),
                                                        format!(
                                                            "{} {}",
                                                            ltr_isolate(m.token),
                                                            macro_label
                                                        ),
                                                        BTN_H_COMPACT,
                                                    )
                                                    .outline()
                                                    .flex_shrink_0()
                                                    .on_click(cx.listener(
                                                        move |_, _, window, cx| {
                                                            let cur = area_ins
                                                                .read(cx)
                                                                .value()
                                                                .to_string();
                                                            area_ins.update(cx, |s, cx| {
                                                                s.set_value(
                                                                    format!("{cur}{tok}"),
                                                                    window,
                                                                    cx,
                                                                )
                                                            });
                                                            cx.notify();
                                                        },
                                                    ))
                                                },
                                            ))
                                    }))
                                }),
                        )
                    })
                    // 内容区 B：Lua 5.5 极速内嵌脚本编辑器
                    .when(draft_content_mode == "lua", |col| {
                        let lua_tpl_date = lua_area.clone();
                        let lua_tpl_wrap = lua_area.clone();
                        let sample_date = sample_for_lua_tpl.clone();
                        col.child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(i18n::t_or_str(
                                            "",
                                            "Lua 5.5 沙箱（<1ms）：可用 trigger / args[1..N] / clipboard，用 return 返回替换文本（支持 {cursor}）",
                                            "Lua 5.5 sandbox (<1ms): trigger / args[1..N] / clipboard available; return replacement text ({cursor} supported)",
                                        )),
                                )
                                .child(
                                    h_dir()
                                        .gap(px(6.0))
                                        .flex_shrink_0()
                                        .flex_wrap()
                                        .child(
                                            std_button(
                                                "te-lua-tpl-date",
                                                i18n::t_or_str(
                                                    "",
                                                    "填入 date-* N 天前日期模板",
                                                    "Insert date-* offset template",
                                                ),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .icon(t3k_btn_icon("sparkles"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                lua_tpl_date.update(cx, |s, cx| {
                                                    s.set_value(
                                                        te_lua_template_code("date_offset"),
                                                        window,
                                                        cx,
                                                    )
                                                });
                                                if this
                                                    .lazy_input(LazyInputSlot::TeTrigger)
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .is_empty()
                                                {
                                                    this.lazy_input(LazyInputSlot::TeTrigger)
                                                        .update(cx, |s, cx| {
                                                            s.set_value("date-*", window, cx)
                                                        });
                                                    this.ui_strings.insert(
                                                        "te_draft_match_mode".into(),
                                                        "wildcard".into(),
                                                    );
                                                    this.ui_strings.insert(
                                                        "te_draft_mode".into(),
                                                        "delimiter".into(),
                                                    );
                                                }
                                                if sample_date.read(cx).value().trim().is_empty() {
                                                    sample_date.update(cx, |s, cx| {
                                                        s.set_value("date-7", window, cx)
                                                    });
                                                }
                                                cx.notify();
                                            })),
                                        )
                                        .child(
                                            std_button(
                                                "te-lua-tpl-wrap",
                                                i18n::t_or_str(
                                                    "",
                                                    "参数+剪贴板模板",
                                                    "Arg + clipboard template",
                                                ),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .icon(t3k_btn_icon("code"))
                                            .on_click(cx.listener(move |_, _, window, cx| {
                                                lua_tpl_wrap.update(cx, |s, cx| {
                                                    s.set_value(
                                                        te_lua_template_code("upper_wrap"),
                                                        window,
                                                        cx,
                                                    )
                                                });
                                                cx.notify();
                                            })),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .font_family(cached_mono_font_family())
                                .child(t3k_textarea(&lua_area)),
                        )
                    })
                    // 内容区 C：外部脚本编辑器（PowerShell / Python / Node / AHK）
                    .when(draft_content_mode == "external_script", |col| {
                        let ext_tpl_code = ext_code_area.clone();
                        let ext_lang_for_tpl = draft_ext_lang.clone();
                        let sample_ext = sample_for_ext_tpl.clone();
                        col.child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    segmented_track(pal)
                                        .child(
                                            segmented_item(
                                                "te-ext-ps",
                                                "PowerShell",
                                                draft_ext_lang == "powershell",
                                                25.0,
                                                pal,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.ui_strings.insert(
                                                    "te_draft_ext_lang".into(),
                                                    "powershell".into(),
                                                );
                                                cx.notify();
                                            })),
                                        )
                                        .child(
                                            segmented_item(
                                                "te-ext-py",
                                                "Python",
                                                draft_ext_lang == "python",
                                                25.0,
                                                pal,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.ui_strings.insert(
                                                    "te_draft_ext_lang".into(),
                                                    "python".into(),
                                                );
                                                cx.notify();
                                            })),
                                        )
                                        .child(
                                            segmented_item(
                                                "te-ext-node",
                                                "Node.js",
                                                draft_ext_lang == "node",
                                                25.0,
                                                pal,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.ui_strings.insert(
                                                    "te_draft_ext_lang".into(),
                                                    "node".into(),
                                                );
                                                cx.notify();
                                            })),
                                        )
                                        .child(
                                            segmented_item(
                                                "te-ext-ahk",
                                                "AHK v2",
                                                draft_ext_lang == "ahk",
                                                25.0,
                                                pal,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.ui_strings
                                                    .insert("te_draft_ext_lang".into(), "ahk".into());
                                                cx.notify();
                                            })),
                                        ),
                                )
                                .child(
                                    std_button(
                                        "te-ext-tpl-date",
                                        i18n::t_or_str(
                                            "",
                                            "填入当前语言 date-* 模板",
                                            "Insert date-* template",
                                        ),
                                        BTN_H_COMPACT,
                                    )
                                    .outline()
                                    .icon(t3k_btn_icon("sparkles"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        ext_tpl_code.update(cx, |s, cx| {
                                            s.set_value(
                                                te_ext_template_code(&ext_lang_for_tpl),
                                                window,
                                                cx,
                                            )
                                        });
                                        if this
                                            .lazy_input(LazyInputSlot::TeTrigger)
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .is_empty()
                                        {
                                            this.lazy_input(LazyInputSlot::TeTrigger).update(
                                                cx,
                                                |s, cx| s.set_value("date-*", window, cx),
                                            );
                                            this.ui_strings.insert(
                                                "te_draft_match_mode".into(),
                                                "wildcard".into(),
                                            );
                                            this.ui_strings
                                                .insert("te_draft_mode".into(), "delimiter".into());
                                        }
                                        if sample_ext.read(cx).value().trim().is_empty() {
                                            sample_ext.update(cx, |s, cx| {
                                                s.set_value("date-7", window, cx)
                                            });
                                        }
                                        cx.notify();
                                    })),
                                ),
                        )
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_muted)
                                .child(i18n::t_or_str(
                                    "",
                                    "静默无黑框执行：stdin 传入命中触发串，环境变量注入 TOOLS3000_TRIGGER / TOOLS3000_ARG1..N / TOOLS3000_CLIPBOARD，stdout 作为替换输出。",
                                    "Silent pipe execution: stdin receives matched trigger; env provides TOOLS3000_TRIGGER / TOOLS3000_ARG1..N / TOOLS3000_CLIPBOARD; stdout is pasted.",
                                )),
                        )
                        .child(
                            div()
                                .w_full()
                                .font_family(cached_mono_font_family())
                                .child(t3k_textarea(&ext_code_area)),
                        )
                        .child(
                            div()
                                .flex()
                                .when(modal_is_narrow, |d| d.flex_col())
                                .when(!modal_is_narrow, |d| d.flex_row_dir())
                                .gap(px(8.0))
                                .child(
                                    div().flex_1().min_w_0().child(
                                        t3k_input(&ext_interp_inp, BTN_H_STANDARD).cleanable(true),
                                    ),
                                )
                                .child(
                                    div()
                                        .w(px(210.0))
                                        .min_w_0()
                                        .child(t3k_input(&ext_timeout_inp, BTN_H_STANDARD)),
                                ),
                        )
                    })
                    // 轻量沙箱「试跑测试」行
                    .child(
                        v_flex()
                            .p(px(11.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(
                                        div().flex_1().min_w(px(180.0)).child(
                                            t3k_input(&test_sample_inp, BTN_H_STANDARD)
                                                .cleanable(true),
                                        ),
                                    )
                                    .child(
                                        std_button(
                                            "te-test-run",
                                            if test_running {
                                                i18n::t_or_str("", "试跑中...", "Testing...")
                                            } else {
                                                i18n::t_or_str("", "试跑测试", "Test Rule")
                                            },
                                            BTN_H_STANDARD,
                                        )
                                        .outline()
                                        .disabled(test_running)
                                        .icon(t3k_btn_icon("play"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let trig = this
                                                .lazy_input(LazyInputSlot::TeTrigger)
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_string();
                                            let rep = body_for_test.read(cx).value().to_string();
                                            let lbl = this
                                                .lazy_input(LazyInputSlot::TeLabel)
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_string();
                                            let lua_code =
                                                lua_for_test.read(cx).value().to_string();
                                            let ext_code =
                                                ext_for_test.read(cx).value().to_string();
                                            let ext_interp = interp_for_test
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_string();
                                            let ext_timeout = timeout_for_test
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .parse::<i64>()
                                                .unwrap_or(3000);
                                            let sample =
                                                sample_for_test.read(cx).value().to_string();
                                            if trig.is_empty() || sample.trim().is_empty() {
                                                this.toast_text = Some((
                                                    i18n::t_or_str(
                                                        "",
                                                        "请先填写触发词与试跑示例（如 date-7）",
                                                        "Enter both trigger and sample input (e.g. date-7)",
                                                    ),
                                                    true,
                                                ));
                                                cx.notify();
                                                return;
                                            }
                                            if !is_ipc_connected() {
                                                let res = if cur_content_test != "text" {
                                                    json!({
                                                        "success": false,
                                                        "matched": false,
                                                        "error": i18n::t_or_str(
                                                            "",
                                                            "脚本规则试跑需通过 Tools3000.exe 联机执行",
                                                            "Script testing requires Tools3000.exe host connection"
                                                        )
                                                    })
                                                } else if cur_match_test == "wildcard" {
                                                    match te_offline_wildcard_match(
                                                        &trig,
                                                        &sample,
                                                        draft_case_sens,
                                                    ) {
                                                        Some((mt, caps)) => {
                                                            let (b, _, a) =
                                                                expand_text_expander_preview_with_args(
                                                                    &rep, &mt, &caps,
                                                                );
                                                            json!({
                                                                "success": true,
                                                                "matched": true,
                                                                "matchedText": mt,
                                                                "captures": caps,
                                                                "output": format!("{b}{a}"),
                                                                "elapsedMs": 0
                                                            })
                                                        }
                                                        None => json!({
                                                            "success": true,
                                                            "matched": false
                                                        }),
                                                    }
                                                } else {
                                                    let (b, _, a) =
                                                        expand_text_expander_preview_with_args(
                                                            &rep,
                                                            sample.trim(),
                                                            &[],
                                                        );
                                                    json!({
                                                        "success": true,
                                                        "matched": true,
                                                        "matchedText": sample.trim(),
                                                        "captures": [],
                                                        "output": format!("{b}{a}"),
                                                        "elapsedMs": 0
                                                    })
                                                };
                                                this.ui_strings.insert(
                                                    "te_test_result_json".into(),
                                                    res.to_string(),
                                                );
                                                cx.notify();
                                                return;
                                            }
                                            let mut test_scope_apps = cur_scope_apps_test.clone();
                                            for p in parse_te_scope_apps_str(
                                                &scope_inp_for_test.read(cx).value(),
                                            ) {
                                                if !test_scope_apps
                                                    .iter()
                                                    .any(|x| x.eq_ignore_ascii_case(&p))
                                                {
                                                    test_scope_apps.push(p);
                                                }
                                            }
                                            let rule_payload = build_te_rule_payload(
                                                this.media_todo.te_editing_id.as_deref().unwrap_or(""),
                                                &trig,
                                                &rep,
                                                &lbl,
                                                true,
                                                &cur_mode_test,
                                                draft_case_sens,
                                                draft_fw_sens,
                                                draft_keep_delim,
                                                &cur_match_test,
                                                &cur_content_test,
                                                &lua_code,
                                                &cur_ext_lang_test,
                                                &ext_code,
                                                &ext_interp,
                                                ext_timeout,
                                                &cur_scope_test,
                                                &test_scope_apps,
                                            );
                                            this.ui_flags.insert("te_test_running".into(), true);
                                            this.ui_strings.remove("te_test_result_json");
                                            cx.notify();
                                            this.call_rpc_media_cb(
                                                "textExpander.testRule",
                                                json!({
                                                    "rule": rule_payload,
                                                    "sampleInput": sample
                                                }),
                                                12_000,
                                                window,
                                                cx,
                                                |view, resp, _window, _cx| {
                                                    view.ui_flags
                                                        .insert("te_test_running".into(), false);
                                                    view.ui_strings.insert(
                                                        "te_test_result_json".into(),
                                                        resp.to_string(),
                                                    );
                                                },
                                            );
                                        })),
                                    ),
                            )
                            .when_some(test_result_val, |col, res| {
                                let ok =
                                    res.get("success").and_then(Value::as_bool).unwrap_or(false);
                                let matched =
                                    res.get("matched").and_then(Value::as_bool).unwrap_or(false);
                                let elapsed =
                                    res.get("elapsedMs").and_then(Value::as_i64).unwrap_or(0);
                                let out_str = res
                                    .get("output")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .replace('\r', "")
                                    .replace('\n', " ↵ ");
                                let err_raw =
                                    res.get("error").and_then(Value::as_str).unwrap_or("");
                                let caps: Vec<String> = res
                                    .get("captures")
                                    .and_then(Value::as_array)
                                    .map(|a| {
                                        a.iter()
                                            .filter_map(Value::as_str)
                                            .map(String::from)
                                            .collect()
                                    })
                                    .unwrap_or_default();
                                col.child(
                                    h_dir()
                                        .gap(px(6.0))
                                        .flex_wrap()
                                        .items_center()
                                        .child(status_pill(
                                            if !ok {
                                                pal.danger
                                            } else if matched {
                                                pal.success
                                            } else {
                                                pal.warning
                                            },
                                            if !ok {
                                                i18n::t_or_str("", "试跑失败", "Failed")
                                            } else if matched {
                                                i18n::t_or_str("", "命中展开", "Matched")
                                            } else {
                                                i18n::t_or_str("", "未命中", "No Match")
                                            },
                                            pal,
                                        ))
                                        .children(caps.into_iter().enumerate().map(|(ci, val)| {
                                            inline_code_pill(format!("arg{}={}", ci + 1, val), pal)
                                        }))
                                        .when(ok && matched, |r| {
                                            r.child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .font_family(cached_mono_font_family())
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_primary)
                                                    .child(out_str),
                                            )
                                            .child(inline_code_pill(format!("{elapsed} ms"), pal))
                                        })
                                        .when(!ok && !err_raw.is_empty(), |r| {
                                            r.child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.danger)
                                                    .child(te_friendly_rule_error(err_raw)),
                                            )
                                        }),
                                )
                            }),
                    ),
            );

        let footer = h_dir()
            .id("te-editor-modal-footer")
            .w_full()
            .flex_shrink_0()
            .px(px(16.0))
            .py(px(10.0))
            .border_t_1()
            .border_color(pal.divider)
            .bg(pal.surface_elevated)
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap(px(8.0))
            .child(
                h_dir()
                    .gap(px(8.0))
                    .items_center()
                    .child(
                        Switch::new("te-draft-enabled-sw")
                            .checked(draft_enabled)
                            .on_change(cx.listener(|this, next_en, _, cx| {
                                this.ui_flags.insert("te_draft_enabled".into(), *next_en);
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_secondary)
                            .child(if draft_enabled {
                                i18n::tr_zh("已启用")
                            } else {
                                i18n::tr_zh("已暂停")
                            }),
                    ),
            )
            .child(
                h_dir()
                    .gap(px(8.0))
                    .items_center()
                    .child(
                        std_button("te-cancel-rule", i18n::tr_zh_str("取消"), BTN_H_STANDARD)
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_text_expander_modal(cx);
                            })),
                    )
                    .child(
                        std_button("te-save-rule", i18n::tr_zh_str("保存短语规则"), BTN_H_STANDARD)
                            .primary()
                            .icon(t3k_btn_icon("check"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let trig = this
                                    .lazy_input(LazyInputSlot::TeTrigger)
                                    .read(cx)
                                    .value()
                                    .trim()
                                    .to_string();
                                let rep = body_for_save.read(cx).value().to_string();
                                let lbl = this
                                    .lazy_input(LazyInputSlot::TeLabel)
                                    .read(cx)
                                    .value()
                                    .trim()
                                    .to_string();
                                let lua_code = lua_for_save.read(cx).value().to_string();
                                let ext_code = ext_for_save.read(cx).value().to_string();
                                let ext_interp =
                                    interp_for_save.read(cx).value().trim().to_string();
                                let ext_timeout = timeout_for_save
                                    .read(cx)
                                    .value()
                                    .trim()
                                    .parse::<i64>()
                                    .unwrap_or(3000);
                                let max_trig = if cur_match_save == "regex" { 128 } else { 64 };
                                if trig.is_empty() {
                                    this.toast_text = Some((
                                        i18n::tr_zh_str("请填写触发缩写与展开内容"),
                                        true,
                                    ));
                                    cx.notify();
                                    return;
                                }
                                if trig.chars().count() > max_trig {
                                    this.toast_text = Some((
                                        i18n::tr_zh_str("触发缩写长度不可超过 64 个字符"),
                                        true,
                                    ));
                                    cx.notify();
                                    return;
                                }
                                let content_missing = match cur_content_save.as_str() {
                                    "lua" => lua_code.trim().is_empty(),
                                    "external_script" => ext_code.trim().is_empty(),
                                    _ => rep.is_empty(),
                                };
                                if content_missing {
                                    let msg = match cur_content_save.as_str() {
                                        "lua" => te_friendly_rule_error("empty_lua_script"),
                                        "external_script" => {
                                            te_friendly_rule_error("empty_external_script")
                                        }
                                        _ => i18n::tr_zh_str("请填写触发缩写与展开内容"),
                                    };
                                    this.toast_text = Some((msg, true));
                                    cx.notify();
                                    return;
                                }
                                let mut final_scope_apps = cur_scope_apps_save.clone();
                                for p in parse_te_scope_apps_str(
                                    &scope_inp_for_save.read(cx).value(),
                                ) {
                                    if !final_scope_apps
                                        .iter()
                                        .any(|x| x.eq_ignore_ascii_case(&p))
                                    {
                                        final_scope_apps.push(p);
                                    }
                                }
                                if cur_scope_save != "all" && final_scope_apps.is_empty() {
                                    this.toast_text = Some((
                                        te_friendly_rule_error("empty_scope_apps"),
                                        true,
                                    ));
                                    cx.notify();
                                    return;
                                }
                                let eid = this.media_todo.te_editing_id.clone().unwrap_or_default();
                                let payload = build_te_rule_payload(
                                    &eid,
                                    &trig,
                                    &rep,
                                    &lbl,
                                    draft_enabled,
                                    &cur_mode_save,
                                    draft_case_sens,
                                    draft_fw_sens,
                                    draft_keep_delim,
                                    &cur_match_save,
                                    &cur_content_save,
                                    &lua_code,
                                    &cur_ext_lang_save,
                                    &ext_code,
                                    &ext_interp,
                                    ext_timeout,
                                    &cur_scope_save,
                                    &final_scope_apps,
                                );
                                let body_clr = body_for_save.clone();
                                let lua_clr = lua_for_save.clone();
                                let ext_clr = ext_for_save.clone();
                                let scope_clr = scope_inp_for_save.clone();
                                this.call_rpc_media_cb(
                                    "textExpander.upsertRule",
                                    payload,
                                    8000,
                                    window,
                                    cx,
                                    move |view, resp, window, cx| {
                                        let ok = resp
                                            .get("success")
                                            .and_then(Value::as_bool)
                                            .unwrap_or(false);
                                        if !ok {
                                            let err_code = resp
                                                .get("error")
                                                .and_then(Value::as_str)
                                                .unwrap_or("");
                                            view.toast_text =
                                                Some((te_friendly_rule_error(err_code), true));
                                            return;
                                        }
                                        if let Some(arr) =
                                            resp.get("rules").and_then(Value::as_array)
                                        {
                                            view.media_todo.te_rules = arr.clone();
                                        }
                                        view.lazy_input(LazyInputSlot::TeTrigger)
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                        view.lazy_input(LazyInputSlot::TeLabel)
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                        body_clr.update(cx, |s, cx| s.set_value("", window, cx));
                                        lua_clr.update(cx, |s, cx| s.set_value("", window, cx));
                                        ext_clr.update(cx, |s, cx| s.set_value("", window, cx));
                                        scope_clr.update(cx, |s, cx| s.set_value("", window, cx));
                                        view.ui_strings
                                            .insert("te_draft_scope_mode".into(), "all".into());
                                        view.ui_strings
                                            .insert("te_draft_scope_apps".into(), String::new());
                                        view.close_text_expander_modal(cx);
                                        view.toast_text = Some((
                                            i18n::tr_zh_str("已保存快捷短语规则"),
                                            false,
                                        ));
                                        view.fetch_domain_for_page("text_expander", cx);
                                    },
                                );
                            })),
                    ),
            );

        Some(
            div()
                .id("te-editor-modal-backdrop")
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
                    cx.listener(|this, _, _, cx| {
                        this.close_text_expander_modal(cx);
                    }),
                )
                .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                    let Some(origin_raw) = this.ui_strings.get(TE_MODAL_KEY_DRAG_ORIGIN).cloned()
                    else {
                        return;
                    };
                    if ev.pressed_button != Some(MouseButton::Left) {
                        this.ui_strings.remove(TE_MODAL_KEY_DRAG_ORIGIN);
                        cx.notify();
                        return;
                    }
                    let Some((sx, sy, bx, by)) = decode_te_drag_origin(&origin_raw) else {
                        this.ui_strings.remove(TE_MODAL_KEY_DRAG_ORIGIN);
                        cx.notify();
                        return;
                    };
                    let raw_next_dx = bx + (f32::from(ev.position.x) - sx);
                    let raw_next_dy = by + (f32::from(ev.position.y) - sy);
                    let (next_dx, next_dy) = clamp_text_expander_modal_offset(
                        raw_next_dx,
                        raw_next_dy,
                        vp_w,
                        vp_h,
                        modal_w,
                        modal_max_h,
                    );
                    this.ui_strings
                        .insert(TE_MODAL_KEY_OFFSET_X.into(), format!("{next_dx:.2}"));
                    this.ui_strings
                        .insert(TE_MODAL_KEY_OFFSET_Y.into(), format!("{next_dy:.2}"));
                    cx.notify();
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _ev: &MouseUpEvent, _, cx| {
                        if this.ui_strings.remove(TE_MODAL_KEY_DRAG_ORIGIN).is_some() {
                            cx.notify();
                        }
                    }),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _ev: &MouseUpEvent, _, cx| {
                        if this.ui_strings.remove(TE_MODAL_KEY_DRAG_ORIGIN).is_some() {
                            cx.notify();
                        }
                    }),
                )
                .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                    if ev.keystroke.key.eq_ignore_ascii_case("escape") {
                        cx.stop_propagation();
                        this.close_text_expander_modal(cx);
                    }
                }))
                .child(
                    v_flex()
                        .id("te-editor-modal-card")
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
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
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
    fn clamp_text_expander_modal_offset_keeps_modal_inside_viewport() {
        // 1280x800 视口，弹窗 760x688：最大允许水平偏移 (1280-760)/2 - 12 = 248，垂直 (800-688)/2 - 12 = 44
        assert_eq!(
            clamp_text_expander_modal_offset(60.0, -25.0, 1280.0, 800.0, 760.0, 688.0),
            (60.0, -25.0)
        );
        assert_eq!(
            clamp_text_expander_modal_offset(999.0, -999.0, 1280.0, 800.0, 760.0, 688.0),
            (248.0, -44.0)
        );
        assert_eq!(
            clamp_text_expander_modal_offset(-500.0, 300.0, 1280.0, 800.0, 760.0, 688.0),
            (-248.0, 44.0)
        );
        // 弹窗尺寸接近或超过视口时强制夹紧归零，严防拖出可视区
        assert_eq!(
            clamp_text_expander_modal_offset(120.0, 80.0, 760.0, 688.0, 760.0, 688.0),
            (0.0, 0.0)
        );
        assert_eq!(
            clamp_text_expander_modal_offset(-40.0, 40.0, 600.0, 500.0, 760.0, 688.0),
            (0.0, 0.0)
        );
    }

    #[test]
    fn clamp_text_expander_modal_offset_handles_invalid_and_non_finite_values() {
        assert_eq!(
            clamp_text_expander_modal_offset(100.0, 100.0, -1280.0, 800.0, 760.0, 600.0),
            (0.0, 0.0)
        );
        assert_eq!(
            clamp_text_expander_modal_offset(100.0, 100.0, 1280.0, 0.0, 760.0, 600.0),
            (0.0, 0.0)
        );
        assert_eq!(
            clamp_text_expander_modal_offset(100.0, 100.0, 1280.0, 800.0, -10.0, 600.0),
            (0.0, 0.0)
        );
        assert_eq!(
            clamp_text_expander_modal_offset(f32::NAN, f32::INFINITY, 1280.0, 800.0, 760.0, 600.0),
            (0.0, 0.0)
        );
        assert_eq!(
            clamp_text_expander_modal_offset(30.0, 20.0, f32::NAN, 800.0, 760.0, 600.0),
            (0.0, 0.0)
        );
    }

    #[test]
    fn text_expander_modal_size_and_drag_origin_recenter_roundtrip() {
        // 大屏 1440x900：宽封顶 760px，高 900 * 0.86 = 774px
        let (w, h) = compute_text_expander_modal_size(1440.0, 900.0);
        assert!((w - 760.0).abs() < 0.01);
        assert!((h - 774.0).abs() < 0.01);

        // 窄屏 640x600：640 * 0.92 = 588.8px，高 600 * 0.86 = 516px
        let (w2, h2) = compute_text_expander_modal_size(640.0, 600.0);
        assert!((w2 - 588.8).abs() < 0.01);
        assert!((h2 - 516.0).abs() < 0.01);

        // 非法尺寸安全兜底
        assert_eq!(compute_text_expander_modal_size(-100.0, 0.0), (320.0, 320.0));

        // 拖拽起点编解码与双击回中重置
        let mut ui_strings = HashMap::new();
        ui_strings.insert(TE_MODAL_KEY_OFFSET_X.into(), "120.50".into());
        ui_strings.insert(TE_MODAL_KEY_OFFSET_Y.into(), "-30.25".into());
        ui_strings.insert(
            TE_MODAL_KEY_DRAG_ORIGIN.into(),
            encode_te_drag_origin(400.0, 200.0, 120.5, -30.25),
        );
        assert_eq!(parse_te_modal_offset_pair(&ui_strings), (120.5, -30.25));
        assert_eq!(
            decode_te_drag_origin(ui_strings.get(TE_MODAL_KEY_DRAG_ORIGIN).unwrap()),
            Some((400.0, 200.0, 120.5, -30.25))
        );

        reset_te_modal_offset_map(&mut ui_strings);
        assert_eq!(parse_te_modal_offset_pair(&ui_strings), (0.0, 0.0));
        assert!(!ui_strings.contains_key(TE_MODAL_KEY_DRAG_ORIGIN));

        assert_eq!(decode_te_drag_origin(""), None);
        assert_eq!(decode_te_drag_origin("1,2,3"), None);
        assert_eq!(decode_te_drag_origin("1,2,NaN,4"), None);
    }

    #[test]
    fn text_expander_modal_icons_are_statically_embedded() {
        use gpui_kit::AssetSource as _;
        for icon in [
            "grip-vertical",
            "file-text",
            "rotate-ccw",
            "x",
            "info",
            "eye",
            "chevron-down",
            "chevron-up",
            "sparkles",
            "code",
            "play",
            "check",
            "app-window",
            "crosshair",
            "plus",
            "shield",
        ] {
            let path = crate::assets_icons::t3k_icon_path(icon);
            let loaded = crate::assets_icons::Tools3000Assets
                .load(path.as_ref())
                .expect("load icon ok");
            assert!(
                loaded.is_some(),
                "missing embedded svg for text expander modal icon {icon} -> {path}"
            );
        }
    }
}
