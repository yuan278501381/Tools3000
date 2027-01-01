// ─────────────────────────────────────────────────────────────────────────────
// settings_control/window_manager_stage.rs — SnapZones 通用数学求解舞台与操作面板
// ─────────────────────────────────────────────────────────────────────────────

use super::*;
use gpui_kit::component::input::InputState;
use gpui_kit::Entity;
use crate::responsive_primitives::{solve_monitor_stage_layout, StageLayoutMode};
use crate::views::settings_view::SnapZoneRect;
use super::wm_layout_preview::{
    add_free_preview_zone, delete_preview_zone, largest_preview_zone_index,
    render_preview_zone_edge_handle, render_zone_pct_stepper, split_preview_zone,
};
use super::wm_layout_support::{
    effective_snap_layout_gap_px, preview_zone_rect_px, remove_snap_layout_state,
    scale_gap_to_preview_px,
};

pub(super) struct WmSnapZonesStageCtx {
    pub pal: GpuiPalette,
    pub card_container_w: f32,
    pub sel_mon_phys_w: u32,
    pub sel_mon_phys_h: u32,
    pub sel_mon_name: String,
    pub sel_mon_aspect: String,
    pub new_grid_open: bool,
    pub new_grid_rows: usize,
    pub new_grid_cols: usize,
    pub active_is_builtin: bool,
    pub global_zone_gap_px: i32,
    pub active_raw_layout_opt: Option<Value>,
    pub preview_layout: Option<SnapLayoutModel>,
    pub preview_layout_id: String,
    pub preview_template_opt: Option<Value>,
    pub selected_preview_zone: Option<usize>,
    pub preview_zones_all: Vec<SnapZoneRect>,
    pub preview_free_mode_effective: bool,
    pub raw_layouts: Vec<Value>,
    pub raw_lays_del: Vec<Value>,
    pub bindings_del: serde_json::Map<String, Value>,
    pub active_lay_id_ops: String,
    pub active_lay_name_ops: String,
    pub wm_zone_w_inp: Entity<gpui_kit::component::input::InputState>,
    pub wm_zone_h_inp: Entity<gpui_kit::component::input::InputState>,
    pub wm_zone_x_inp: Entity<gpui_kit::component::input::InputState>,
    pub wm_zone_y_inp: Entity<gpui_kit::component::input::InputState>,
}

impl SettingsAppView {
    pub(super) fn render_wm_snap_zones_stage_section(
        &mut self,
        ctx: WmSnapZonesStageCtx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let WmSnapZonesStageCtx {
            pal,
            card_container_w,
            sel_mon_phys_w,
            sel_mon_phys_h,
            sel_mon_name,
            sel_mon_aspect,
            new_grid_open,
            new_grid_rows,
            new_grid_cols,
            active_is_builtin,
            global_zone_gap_px,
            active_raw_layout_opt,
            preview_layout,
            preview_layout_id,
            preview_template_opt,
            selected_preview_zone,
            preview_zones_all,
            preview_free_mode_effective,
            raw_layouts,
            raw_lays_del,
            bindings_del,
            active_lay_id_ops,
            active_lay_name_ops,
            wm_zone_w_inp,
            wm_zone_h_inp,
            wm_zone_x_inp,
            wm_zone_y_inp,
        } = ctx;

        // 内置布局只读不显示右侧区块编辑面板；新建布局预览与自定义布局显示「布局操作」
        let show_ops_panel =
            preview_layout.is_some() && (new_grid_open || !active_is_builtin);
        let stage_layout = solve_monitor_stage_layout(
            card_container_w,
            sel_mon_phys_w,
            sel_mon_phys_h,
            600.0,
            240.0,
            350.0,
            10.0,
            if show_ops_panel { 236.0 } else { 0.0 },
            20.0,
            48.0,
        );
        let stage_w = stage_layout.stage_inner_width.round().max(120.0);
        let stage_h = stage_layout.stage_inner_height.round().max(80.0);
        let stage_stacked = stage_layout.mode == StageLayoutMode::Stacked;

                        let usable_h = (stage_h - 10.0).max(60.0);
                        // 将布局真实间距像素按当前显示器物理分辨率等比映射到预览舞台，实时反映全局/布局间距设置
                        let active_gap_px = if new_grid_open {
                            global_zone_gap_px
                        } else {
                            effective_snap_layout_gap_px(active_raw_layout_opt.as_ref(), global_zone_gap_px)
                        };
                        let stage_gap_px = scale_gap_to_preview_px(active_gap_px, stage_w, sel_mon_phys_w as f32);
                        // 内置布局只读展示；新建布局预览可直接编辑临时布局
                        let preview_readonly = !new_grid_open && active_is_builtin;
                        let zones_canvas = div()
                            .relative()
                            .w(px(stage_w))
                            .h(px(usable_h))
                            .when(preview_layout.is_none(), |stage| {
                                stage.child(
                                    div()
                                        .absolute()
                                        .inset_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh_str("暂无数据")),
                                )
                            })
                            .when_some(preview_layout.clone(), |stage, lay| {
                                let snapshot_base = lay.zones.clone();
                                let lid_base = preview_layout_id.clone();
                                let tpl_base = preview_template_opt.clone();
                                let selected_base = selected_preview_zone;
                                stage.children(lay.zones.into_iter().enumerate().map(|(zi, z)| {
                                    let (x, y, w, h) = preview_zone_rect_px(&z, stage_w, usable_h, stage_gap_px, 12.0);
                                    let pct_w = (z.w_pct * 100.0).round() as u32;
                                    let pct_h = (z.h_pct * 100.0).round() as u32;
                                    let show_dim = w >= 82.0 && h >= 58.0;
                                    // 内置布局与新建预览只读展示，不显示选中高亮与可编辑光标
                                    let selected = !preview_readonly && selected_base == Some(zi);
                                    let zone_bg = if selected {
                                        if pal.dark {
                                            hex_alpha(pal.accent_hex, 0x3A)
                                        } else {
                                            hex_alpha(pal.accent_hex, 0x18)
                                        }
                                    } else if pal.dark {
                                        hex_alpha(pal.accent_hex, 0x22)
                                    } else {
                                        hex_alpha(0xFFFFFF, 0xDE)
                                    };
                                    let lid_start = lid_base.clone();
                                    let tpl_start = tpl_base.clone();
                                    let snap_start = snapshot_base.clone();
                                    let mut zone_el = div()
                                        .absolute()
                                        .left(px(x))
                                        .top(px(y))
                                        .w(px(w))
                                        .h(px(h))
                                        .rounded(px(7.0))
                                        .bg(zone_bg)
                                        .border_1()
                                        .border_color(if selected { pal.accent } else { pal.accent_border })
                                        .when(!preview_readonly, |d| d.cursor_move())
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(4.0))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                                if preview_readonly {
                                                    return;
                                                }
                                                this.ui_values.insert("wm_preview_sel".into(), json!(zi));
                                                // 编辑模式下直接拖动区块即可改变 X/Y 位置（网格/自由布局均支持）
                                                if let Some(tpl) = tpl_start.as_ref() {
                                                    let orig: Vec<Value> = snap_start
                                                        .iter()
                                                        .map(|zz| json!([zz.x_pct, zz.y_pct, zz.w_pct, zz.h_pct]))
                                                        .collect();
                                                    let start_x: f32 = ev.position.x.into();
                                                    let start_y: f32 = ev.position.y.into();
                                                    this.ui_values.insert(
                                                        "wm_preview_drag".into(),
                                                        json!({
                                                            "layoutId": lid_start,
                                                            "edge": "move",
                                                            "freeMode": preview_free_mode_effective,
                                                            "zoneIdx": zi,
                                                            "startX": start_x,
                                                            "startY": start_y,
                                                            "stageW": stage_w,
                                                            "stageH": usable_h,
                                                            "origZones": orig,
                                                            "template": tpl,
                                                        }),
                                                    );
                                                }
                                                cx.notify();
                                            }),
                                        )
                                        .child(
                                            div()
                                                .size(px(24.0))
                                                .rounded(px(99.0))
                                                .bg(pal.accent_soft)
                                                .border_1()
                                                .border_color(pal.accent_border)
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(pal.accent_text)
                                                .child(z.index.to_string()),
                                        )
                                        .when(show_dim, |z_el| {
                                            z_el.child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(format!("{pct_w}% × {pct_h}%")),
                                            )
                                        });
                                    if !preview_readonly
                                        && let Some(tpl) = tpl_base.as_ref() {
                                            for edge in ["left", "right", "top", "bottom"] {
                                                zone_el = zone_el.child(render_preview_zone_edge_handle(
                                                    edge,
                                                    zi,
                                                    lid_base.clone(),
                                                    tpl.clone(),
                                                    snapshot_base.clone(),
                                                    stage_w,
                                                    usable_h,
                                                    selected,
                                                    preview_free_mode_effective,
                                                    pal,
                                                    cx,
                                                ));
                                            }
                                        }
                                    zone_el
                                }))
                            });
                        let monitor_el = div()
                            .w(px(stage_layout.stage_outer_width.round()))
                            .max_w_full()
                            .min_w_0()
                            .child(aluminum_monitor_mockup(
                                stage_w,
                                stage_h,
                                Some(i18n::tr_zh_fmt_str("{{sel_mon_name}} 实际比例 · {{sel_mon_phys_w}}×{{sel_mon_phys_h}} ({{sel_mon_aspect}})", &[("sel_mon_name", &sel_mon_name.to_string()), ("sel_mon_phys_w", &format!("{}", sel_mon_phys_w)), ("sel_mon_phys_h", &format!("{}", sel_mon_phys_h)), ("sel_mon_aspect", &sel_mon_aspect.to_string())])),
                                zones_canvas,
                                pal,
                            ));

                        let selected_zone_rect = selected_preview_zone
                            .and_then(|i| preview_zones_all.get(i).cloned());
                        // 同步选中区块的百分比到可手动编辑输入框，并记录本次提交上下文
                        if let Some(zone) = selected_zone_rect.as_ref() {
                            let pw = format!("{}%", (zone.w_pct * 100.0).round() as i32);
                            let ph = format!("{}%", (zone.h_pct * 100.0).round() as i32);
                            let px_val = format!("{}%", (zone.x_pct * 100.0).round() as i32);
                            let py_val = format!("{}%", (zone.y_pct * 100.0).round() as i32);
                            sync_input_from_backend(
                                &mut self.text_input_last_backend,
                                "wm-zone-w-input",
                                &pw,
                                &wm_zone_w_inp,
                                window,
                                cx,
                            );
                            sync_input_from_backend(
                                &mut self.text_input_last_backend,
                                "wm-zone-h-input",
                                &ph,
                                &wm_zone_h_inp,
                                window,
                                cx,
                            );
                            sync_input_from_backend(
                                &mut self.text_input_last_backend,
                                "wm-zone-x-input",
                                &px_val,
                                &wm_zone_x_inp,
                                window,
                                cx,
                            );
                            sync_input_from_backend(
                                &mut self.text_input_last_backend,
                                "wm-zone-y-input",
                                &py_val,
                                &wm_zone_y_inp,
                                window,
                                cx,
                            );
                            if let Some(zi) = selected_preview_zone {
                                let zones_ctx: Vec<Value> = preview_zones_all
                                    .iter()
                                    .map(|z| {
                                        json!([z.x_pct, z.y_pct, z.w_pct, z.h_pct])
                                    })
                                    .collect();
                                self.ui_values.insert(
                                    "wm_zone_pct_ctx".into(),
                                    json!({
                                        "layoutId": preview_layout_id,
                                        "zoneIdx": zi,
                                        "template": preview_template_opt.clone().unwrap_or(Value::Null),
                                        "zones": zones_ctx,
                                    }),
                                );
                            }
                        } else {
                            self.ui_values.remove("wm_zone_pct_ctx");
                        }
                        let zone_count = preview_zones_all.len();
                        let can_edit_layout = preview_template_opt.is_some();
                        let can_delete_zone = selected_preview_zone.is_some()
                            && zone_count > 1
                            && can_edit_layout;

                        let add_zones = preview_zones_all.clone();
                        let add_raw = raw_layouts.clone();
                        let add_lid = preview_layout_id.clone();
                        let add_tpl = preview_template_opt.clone();
                        let lr_zones = preview_zones_all.clone();
                        let lr_raw = raw_layouts.clone();
                        let lr_lid = preview_layout_id.clone();
                        let lr_tpl = preview_template_opt.clone();
                        let lr_sel = selected_preview_zone;
                        let tb_zones = preview_zones_all.clone();
                        let tb_raw = raw_layouts.clone();
                        let tb_lid = preview_layout_id.clone();
                        let tb_tpl = preview_template_opt.clone();
                        let tb_sel = selected_preview_zone;
                        let del_zones = preview_zones_all.clone();
                        let del_raw = raw_layouts.clone();
                        let del_lid = preview_layout_id.clone();
                        let del_tpl = preview_template_opt.clone();
                        let del_sel = selected_preview_zone;
                        let layout_del_lays = raw_lays_del.clone();
                        let layout_del_bindings = bindings_del.clone();
                        let layout_del_id = active_lay_id_ops.clone();
                        let layout_del_name = active_lay_name_ops.clone();
                        let pct_zones = preview_zones_all.clone();
                        let pct_raw = raw_layouts.clone();
                        let pct_lid = preview_layout_id.clone();
                        let pct_tpl = preview_template_opt.clone();

                        let panel_col = v_flex()
                            .min_w_0()
                            .when(stage_stacked, |d| d.w_full())
                            .when(!stage_stacked, |d| d.w(px(stage_layout.inspector_width)))
                            .p(px(12.0))
                            .gap(px(9.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::tr_zh_str("布局操作")),
                                    )
                                    .when(new_grid_open || !active_is_builtin, |row| {
                                        row.when_some(selected_preview_zone, |r, zi| {
                                            r.child(micro_tag(format!("#{}", zi + 1), true, pal))
                                        })
                                    }),
                            )
                            // 内置布局只读：仅显示下方布局级操作（重命名 / 复制副本 / 删除），隐藏区块编辑控件
                            .when(new_grid_open || !active_is_builtin, |col_edit| {
                                col_edit
                            .child(
                                segmented_track(pal)
                                    .w_full()
                                    .child(
                                        segmented_item(
                                            "wm-preview-mode-grid",
                                            i18n::tr_zh_str("网格布局"),
                                            !preview_free_mode_effective,
                                            26.0,
                                            pal,
                                        )
                                        .flex_1()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if new_grid_open {
                                                this.ui_strings.insert("wm_new_layout_kind".into(), "grid".into());
                                                this.reset_wm_new_preview_layout(new_grid_rows, new_grid_cols, false, global_zone_gap_px, cx);
                                            } else {
                                                this.ui_flags.insert("wm_preview_free_mode".into(), false);
                                                this.ui_values.remove("wm_preview_drag");
                                                cx.notify();
                                            }
                                        })),
                                    )
                                    .child(
                                        segmented_item(
                                            "wm-preview-mode-free",
                                            i18n::tr_zh_str("自由布局"),
                                            preview_free_mode_effective,
                                            26.0,
                                            pal,
                                        )
                                        .flex_1()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if new_grid_open {
                                                this.ui_strings.insert("wm_new_layout_kind".into(), "free".into());
                                                this.reset_wm_new_preview_layout(new_grid_rows, new_grid_cols, true, global_zone_gap_px, cx);
                                            } else {
                                                this.ui_flags.insert("wm_preview_free_mode".into(), true);
                                                cx.notify();
                                            }
                                        })),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .whitespace_normal()
                                    .child(if preview_free_mode_effective {
                                        i18n::tr_zh_str("拖动区块可移动位置，拖四边或百分比按钮调整大小")
                                    } else {
                                        i18n::tr_zh_str("点击区块选中，拖动边缘联动调整大小，或用百分比按钮微调")
                                    }),
                            )
                            .child(
                                std_button(
                                    "wm-preview-add-zone",
                                    i18n::tr_zh_str("添加区块"),
                                    BTN_H_COMPACT,
                                )
                                .primary()
                                .w_full()
                                .icon(t3k_btn_icon("plus"))
                                .disabled(!can_edit_layout)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let Some(tpl) = add_tpl.as_ref() else { return; };
                                    let mut next = add_zones.clone();
                                    let new_sel = add_free_preview_zone(&mut next);
                                    this.ui_values.insert("wm_preview_sel".into(), json!(new_sel));
                                    // 保持当前布局模式（网格布局下添加区块不自动切到自由布局）
                                    this.apply_wm_preview_zones(&add_raw, &add_lid, tpl, &next, cx);
                                })),
                            )
                            .child(
                                h_dir()
                                    .w_full()
                                    .gap(px(6.0))
                                    .child(
                                        std_button(
                                            "wm-zone-split-lr",
                                            i18n::tr_zh_str("左右拆分"),
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .flex_1()
                                        .icon(t3k_btn_icon("plus"))
                                        .disabled(!can_edit_layout)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let (Some(tpl), true) = (lr_tpl.as_ref(), !lr_zones.is_empty()) else { return; };
                                            let idx = lr_sel.unwrap_or_else(|| largest_preview_zone_index(&lr_zones));
                                            let mut next = lr_zones.clone();
                                            if let Some(new_sel) = split_preview_zone(&mut next, idx, true) {
                                                this.ui_values.insert("wm_preview_sel".into(), json!(new_sel));
                                                this.apply_wm_preview_zones(&lr_raw, &lr_lid, tpl, &next, cx);
                                            }
                                        })),
                                    )
                                    .child(
                                        std_button(
                                            "wm-zone-split-tb",
                                            i18n::tr_zh_str("上下拆分"),
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .flex_1()
                                        .icon(t3k_btn_icon("plus"))
                                        .disabled(!can_edit_layout)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let (Some(tpl), true) = (tb_tpl.as_ref(), !tb_zones.is_empty()) else { return; };
                                            let idx = tb_sel.unwrap_or_else(|| largest_preview_zone_index(&tb_zones));
                                            let mut next = tb_zones.clone();
                                            if let Some(new_sel) = split_preview_zone(&mut next, idx, false) {
                                                this.ui_values.insert("wm_preview_sel".into(), json!(new_sel));
                                                this.apply_wm_preview_zones(&tb_raw, &tb_lid, tpl, &next, cx);
                                            }
                                        })),
                                    ),
                            )
                            .child(flat_divider(pal))
                            .when_some(selected_zone_rect, |col_el, zone| {
                                let zi = selected_preview_zone.unwrap_or(0);
                                let pct_w = (zone.w_pct * 100.0).round() as i32;
                                let pct_h = (zone.h_pct * 100.0).round() as i32;
                                let pct_x = (zone.x_pct * 100.0).round() as i32;
                                let pct_y = (zone.y_pct * 100.0).round() as i32;
                                col_el.child(
                                    v_flex()
                                        .w_full()
                                        .gap(px(6.0))
                                        .child(
                                            h_dir()
                                                .w_full()
                                                .items_center()
                                                .gap(px(6.0))
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_secondary)
                                                        .child(format!(
                                                            "{} #{}",
                                                            i18n::tr_zh_str("选中区块"),
                                                            zi + 1
                                                        )),
                                                ),
                                        )
                                        .child(render_zone_pct_stepper(
                                            "wm-zone-w",
                                            "w",
                                            &i18n::tr_zh_str("宽"),
                                            pct_w,
                                            wm_zone_w_inp.clone(),
                                            pct_zones.clone(),
                                            pct_raw.clone(),
                                            pct_lid.clone(),
                                            pct_tpl.clone().unwrap_or(Value::Null),
                                            zi,
                                            pal,
                                            cx,
                                        ))
                                        .child(render_zone_pct_stepper(
                                            "wm-zone-h",
                                            "h",
                                            &i18n::tr_zh_str("高"),
                                            pct_h,
                                            wm_zone_h_inp.clone(),
                                            pct_zones.clone(),
                                            pct_raw.clone(),
                                            pct_lid.clone(),
                                            pct_tpl.clone().unwrap_or(Value::Null),
                                            zi,
                                            pal,
                                            cx,
                                        ))
                                        .child(render_zone_pct_stepper(
                                            "wm-zone-x",
                                            "x",
                                            "X",
                                            pct_x,
                                            wm_zone_x_inp.clone(),
                                            pct_zones.clone(),
                                            pct_raw.clone(),
                                            pct_lid.clone(),
                                            pct_tpl.clone().unwrap_or(Value::Null),
                                            zi,
                                            pal,
                                            cx,
                                        ))
                                        .child(render_zone_pct_stepper(
                                            "wm-zone-y",
                                            "y",
                                            "Y",
                                            pct_y,
                                            wm_zone_y_inp.clone(),
                                            pct_zones.clone(),
                                            pct_raw.clone(),
                                            pct_lid.clone(),
                                            pct_tpl.clone().unwrap_or(Value::Null),
                                            zi,
                                            pal,
                                            cx,
                                        )),
                                )
                            })
                            .child(
                                std_button(
                                    "wm-zone-del-btn",
                                    i18n::tr_zh_str("删除区块"),
                                    BTN_H_COMPACT,
                                )
                                .ghost()
                                .w_full()
                                .icon(t3k_btn_icon("trash-2"))
                                .disabled(!can_delete_zone)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let (Some(tpl), Some(idx)) = (del_tpl.as_ref(), del_sel) else { return; };
                                    let mut next = del_zones.clone();
                                    if delete_preview_zone(&mut next, idx) {
                                        let new_sel = idx.min(next.len().saturating_sub(1));
                                        this.ui_values.insert("wm_preview_sel".into(), json!(new_sel));
                                        this.apply_wm_preview_zones(&del_raw, &del_lid, tpl, &next, cx);
                                    }
                                })),
                            )
                            })
                            .when(!active_lay_id_ops.is_empty() && !new_grid_open, |col_del| {
                                col_del
                                    .child(flat_divider(pal))
                                    .child(
                                        std_button(
                                            "wm-lay-del-btn",
                                            i18n::tr_zh_str("删除布局"),
                                            BTN_H_COMPACT,
                                        )
                                        .ghost()
                                        .w_full()
                                        .icon(t3k_btn_icon("trash-2"))
                                        .disabled(active_is_builtin)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if active_is_builtin {
                                                return;
                                            }
                                            let (next_lays, next_bindings, fallback_id) =
                                                remove_snap_layout_state(
                                                    &layout_del_lays,
                                                    &layout_del_bindings,
                                                    &layout_del_id,
                                                );
                                            // 仅在确认弹窗点击「确定」后才通过宿主提交删除；取消时保持当前布局列表与选中态不变
                                            this.open_confirm_modal(
                                                i18n::tr_zh_str("删除布局"),
                                                i18n::tr_zh_fmt_str(
                                                    "确定要删除分屏布局「{{aname}}」吗？删除后绑定此布局的屏幕将回退默认布局。",
                                                    &[("aname", &layout_del_name.to_string())],
                                                ),
                                                i18n::tr_zh_str("确认删除"),
                                                true,
                                                "windowManager.updateSettings",
                                                json!({ "settings": { "snapZones": { "layouts": next_lays, "monitorBindings": Value::Object(next_bindings), "activeLayoutId": fallback_id } } }),
                                                i18n::tr_zh_fmt_str(
                                                    "已删除分屏布局「{{aname}}」",
                                                    &[("aname", &layout_del_name.to_string())],
                                                ),
                                                "window_manager",
                                                cx,
                                            );
                                        })),
                                    )
                                    .when(active_is_builtin, |c| {
                                        c.child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .whitespace_normal()
                                                .child(i18n::tr_zh_str("内置布局不可删除，可复制副本后删除")),
                                        )
                                    })
                            });

        match stage_layout.mode {
            StageLayoutMode::Stacked => v_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .gap(px(12.0))
                .child(monitor_el)
                .when(show_ops_panel, |col_el| col_el.child(panel_col))
                .into_any_element(),
            StageLayoutMode::TwoColumnSplit => {
                if show_ops_panel {
                    h_dir()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .justify_between()
                        .gap(px(20.0))
                        .child(monitor_el)
                        .child(panel_col)
                        .into_any_element()
                } else {
                    h_dir()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .justify_center()
                        .child(monitor_el)
                        .into_any_element()
                }
            }
            StageLayoutMode::ThreeColumnCentered => h_dir()
                .w_full()
                .min_w_0()
                .items_center()
                .justify_center()
                .gap(px(20.0))
                .when(stage_layout.side_balance_width > 0.0, |row| {
                    row.child(div().w(px(stage_layout.side_balance_width)).min_w_0())
                })
                .child(monitor_el)
                .when(show_ops_panel, |row| row.child(panel_col))
                .into_any_element(),
        }
    }
}
