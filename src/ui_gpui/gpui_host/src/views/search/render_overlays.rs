// ─────────────────────────────────────────────────────────────────────────────
// search/render_overlays.rs — 搜索子面板、计算器条、空态首页、右键菜单与详情检视器渲染
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

// ─────────────────────────────────────────────────────────────────────────────
// UI 渲染子组件与 Render 实现 (Quiet Precision 静谧精密纸张美学 · 0 Emoji)
// ─────────────────────────────────────────────────────────────────────────────

impl SearchAppView {
    pub(super) fn render_hit_icon(
        &self,
        hit: &SearchHit,
        box_px: f32,
        icon_px: f32,
        pal: GpuiPalette,
    ) -> gpui_kit::AnyElement {
        if hit.result_type == "command" {
            let icon_name = match hit
                .icon_hint
                .as_deref()
                .map(|s| s.trim().to_ascii_lowercase())
                .as_deref()
            {
                Some("sliders") | Some("sliders-horizontal") => "sliders-horizontal",
                Some("settings") => "settings",
                Some("cpu") => "cpu",
                Some("network") => "network",
                Some("wrench") => "wrench",
                Some("activity") => "activity",
                Some("harddrive") | Some("hard-drive") => "hard-drive",
                Some("filetext") | Some("file-text") => "file-text",
                Some("shield") => "shield",
                Some("monitor") => "monitor",
                Some("bluetooth") => "bluetooth",
                Some("wifi") => "wifi",
                Some("volume") | Some("volume-2") => "volume-2",
                Some("bell") => "bell",
                Some("battery") | Some("battery-charging") => "battery-charging",
                Some("palette") => "palette",
                Some("lock") => "lock",
                Some("globe") => "globe",
                Some("keyboard") => "keyboard",
                Some("mouse") => "mouse",
                Some("printer") => "printer",
                Some("gamepad") | Some("gamepad-2") => "gamepad-2",
                Some("eye") => "eye",
                Some("user") => "user",
                Some("clock") => "clock",
                Some("smartphone") => "smartphone",
                Some("camera") => "camera",
                Some("sparkles") => "sparkles",
                Some("layout") | Some("layout-grid") => "layout-grid",
                Some("terminal") => "terminal",
                Some("disc") => "disc",
                _ => {
                    if hit.is_system_setting {
                        "settings"
                    } else {
                        "terminal"
                    }
                }
            };
            let tint = if hit.is_system_setting {
                if pal.dark { 0x60A5FA } else { 0x2563EB }
            } else if pal.dark {
                0xFBBF24
            } else {
                0xD97706
            };
            return svg_squircle(icon_name, tint, pal.dark, box_px, icon_px).into_any_element();
        }
        if self.settings.icon_style == "native" {
            if let Some(Some(arc_img)) = self.icon_cache.get(&hit.icon_cache_key) {
                let img_px = if box_px <= 22.0 {
                    (box_px - 2.0).max(16.0)
                } else {
                    (box_px - 4.0).max(16.0)
                };
                return div()
                    .size(spx(box_px))
                    .rounded(spx(if box_px <= 22.0 { 4.0 } else { R_CONTROL }))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        img(ImageSource::Image(arc_img.clone()))
                            .size(spx(img_px))
                            .object_fit(ObjectFit::Contain),
                    )
                    .into_any_element();
            }
        }
        let (ic, tint, _) = visual_for_category(hit.category, pal.dark);
        svg_squircle(ic, tint, pal.dark, box_px, icon_px).into_any_element()
    }

    /// 网址直达横幅：识别为 http(s) 网址/可信裸域名时呈现于结果列表最顶部，
    /// 点击按钮或按 Enter 直接在默认浏览器打开；Shift+Enter 仍走网页搜索次选。
    pub(super) fn render_url_direct_banner(
        &self,
        url: &str,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let url_for_click = url.to_string();

        v_flex()
            .p(spx(12.0))
            .rounded(spx(R_CARD))
            .bg(pal.surface_bg)
            .border_1()
            .border_color(pal.border_strong)
            .gap(spx(8.0))
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(spx(12.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .gap(spx(10.0))
                            .items_center()
                            .child(
                                div()
                                    .size(spx(34.0))
                                    .rounded(spx(R_CONTROL))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        lucide_svg("globe", scale_dim(16.5))
                                            .text_color(pal.accent_text),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .gap(spx(2.5))
                                    .child(
                                        div()
                                            .text_size(fpx(TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .text_start_dir()
                                            .child(i18n::tr_zh("直接打开网址")),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .text_size(fpx(TYPE_DISPLAY))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(pal.text_primary)
                                            .text_start_dir()
                                            .truncate()
                                            .child(ltr_isolate(url)),
                                    ),
                            ),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(spx(6.0))
                            .items_center()
                            .child(
                                t3k_button(
                                    "url-direct-open",
                                    i18n::tr_zh_str("直接打开"),
                                    BTN_H_COMPACT,
                                )
                                .primary()
                                .px(spx(12.0))
                                .icon(t3k_btn_icon("globe"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_url_direct(&url_for_click, window, cx);
                                })),
                            ),
                    ),
            )
            .child(
                div()
                    .text_size(fpx(TYPE_CAPTION))
                    .text_color(pal.text_muted)
                    .text_start_dir()
                    .child(i18n::tr_zh("按 Enter 直接在浏览器打开该网址 · Shift+Enter 用网页搜索")),
            )
    }

    pub(super) fn render_calculator_banner(
        &self,
        calc: &CalcResult,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_primary = !self.has_any_rows() || calc.explicit_equals;
        let kind_label = match calc.kind {
            CalcKind::Radix => i18n::tr_zh("进制换算"),
            CalcKind::Unit => i18n::tr_zh("单位换算"),
            CalcKind::Arithmetic => i18n::tr_zh("实时计算"),
        };
        let is_copied = self
            .calc_copied_until
            .map(|t| Instant::now() < t)
            .unwrap_or(false);
        let copied_btn_label = self
            .calc_copied_label
            .clone()
            .unwrap_or_else(|| i18n::tr_zh_str("已复制"));

        v_flex()
            .p(spx(12.0))
            .rounded(spx(R_CARD))
            .bg(pal.surface_bg)
            .border_1()
            .border_color(if is_primary {
                pal.border_strong
            } else {
                pal.border_subtle
            })
            .gap(spx(8.0))
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(spx(12.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .gap(spx(10.0))
                            .items_center()
                            .child(
                                div()
                                    .size(spx(34.0))
                                    .rounded(spx(R_CONTROL))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        lucide_svg("calculator", scale_dim(16.5))
                                            .text_color(pal.accent_text),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .gap(spx(2.5))
                                    .child(
                                        h_dir()
                                            .gap(spx(6.0))
                                            .items_center()
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .text_size(fpx(TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .text_start_dir()
                                                    .truncate()
                                                    .child(ltr_isolate(&calc.expression)),
                                            )
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .px(spx(7.0))
                                                    .py(spx(1.5))
                                                    .rounded(spx(R_CHIP))
                                                    .bg(pal.control_track)
                                                    .border_1()
                                                    .border_color(pal.border_hairline)
                                                    .text_size(fpx(TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(kind_label),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(fpx(TYPE_DISPLAY))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(pal.text_primary)
                                            .text_start_dir()
                                            .child(ltr_isolate(&format!("= {}", calc.display_value))),
                                    ),
                            ),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(spx(6.0))
                            .items_center()
                            .child(
                                t3k_button(
                                    "calc-copy-main",
                                    if is_copied {
                                        copied_btn_label
                                    } else if is_primary {
                                        i18n::tr_zh_str("回车复制")
                                    } else {
                                        i18n::tr_zh_str("复制结果")
                                    },
                                    BTN_H_COMPACT,
                                )
                                .when(is_primary && !is_copied, |b| b.primary())
                                .when(!is_primary || is_copied, |b| b.outline())
                                .px(spx(12.0))
                                .icon(t3k_btn_icon(if is_copied { "check" } else { "copy" }))
                                .on_click(cx.listener(
                                    move |this, ev: &gpui_kit::ClickEvent, _, cx| {
                                        this.copy_calc_result(ev.modifiers().shift, cx);
                                    },
                                )),
                            ),
                    ),
            )
            .when_some(calc.bases.clone(), |col, bases| {
                let items = [("DEC", bases.dec), ("HEX", bases.hex), ("BIN", bases.bin)];
                col.child(
                    h_dir()
                        .gap(spx(6.0))
                        .flex_wrap()
                        .children(items.into_iter().map(|(tag, val)| {
                            let val_copy = val.clone();
                            h_dir()
                                .id(SharedString::from(format!("calc-base-{tag}")))
                                .px(spx(9.5))
                                .py(spx(4.5))
                                .rounded(spx(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(spx(6.0))
                                .items_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(pal.wash_strong))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.copy_text(
                                        val_copy.clone(),
                                        i18n::tr_zh_fmt_str(
                                            "已复制 {{tag}}：{{val}}",
                                            &[("tag", tag), ("val", val_copy.as_str())],
                                        ),
                                        cx,
                                    );
                                }))
                                .child(
                                    div()
                                        .text_size(fpx(TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_muted)
                                        .child(tag),
                                )
                                .child(
                                    div()
                                        .text_size(fpx(TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .child(ltr_isolate(&val)),
                                )
                        })),
                )
            })
    }

    /// 独立居中微晶浮窗：全量 5 分类检索语法速查（彻底脱离主文档流，绝不被结果区或状态栏遮挡）
    pub(super) fn render_syntax_help_modal(
        &self,
        vp_w: f32,
        vp_h: f32,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let filtered: Vec<&SyntaxGuideItem> = SYNTAX_GUIDE_ITEMS
            .iter()
            .filter(|it| self.syntax_tab == "all" || it.tab == self.syntax_tab)
            .collect();
        let total_items = SYNTAX_GUIDE_ITEMS.len();
        let filtered_rows = (filtered.len() + 1) / 2;

        let card_w = (vp_w - scale_dim(48.0)).clamp(
            scale_dim(480.0).min((vp_w - 24.0).max(320.0)),
            scale_dim(780.0),
        );
        let max_card_h = (vp_h - scale_dim(72.0)).clamp(
            scale_dim(260.0).min((vp_h - 40.0).max(200.0)),
            scale_dim(560.0),
        );
        let max_list_h = (max_card_h - scale_dim(104.0)).max(scale_dim(140.0));
        let natural_list_h = (filtered_rows as f32 * scale_dim(56.0) + scale_dim(6.0)).max(scale_dim(60.0));
        let list_h = natural_list_h.min(max_list_h);

        let mut grid = v_flex().gap(spx(5.0)).w_full().pr(spx(6.0));
        for (row_idx, pair) in filtered.chunks(2).enumerate() {
            let mut row = h_dir().gap(spx(6.0)).w_full();
            for (col_idx, item) in pair.iter().enumerate() {
                let example = item.example;
                let desc_i18n = i18n::tr_zh(item.desc);
                let desc_tip = desc_i18n.clone();
                row = row.child(
                    h_dir()
                        .id(SharedString::from(format!("syn-{row_idx}-{col_idx}")))
                        .flex_1()
                        .min_w_0()
                        .px(spx(9.5))
                        .py(spx(6.5))
                        .rounded(spx(R_CONTROL))
                        .bg(pal.surface_elevated)
                        .border_1()
                        .border_color(if item.highlight {
                            pal.accent_border
                        } else {
                            pal.border_hairline
                        })
                        .gap(spx(8.0))
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .hover(|s| s.bg(pal.wash_strong))
                        .tooltip(move |w, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(desc_tip.clone()).build(w, cx)
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.apply_syntax_example(example, window, cx);
                        }))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .gap(spx(2.5))
                                .child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .gap(spx(6.0))
                                        .items_center()
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .px(spx(6.0))
                                                .py(spx(1.5))
                                                .rounded(spx(R_CHIP))
                                                .bg(pal.control_track)
                                                .text_size(fpx(TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .child(i18n::tr_zh(item.group)),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_size(fpx(TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .text_start_dir()
                                                .truncate()
                                                .child(ltr_isolate(item.example)),
                                        ),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .text_size(fpx(TYPE_CAPTION))
                                        .text_color(pal.text_muted)
                                        .text_start_dir()
                                        .truncate()
                                        .child(desc_i18n),
                                ),
                        )
                        .child(
                            lucide_svg(icon_chevron_forward(), scale_dim(13.5))
                                .flex_shrink_0()
                                .text_color(pal.text_muted),
                        ),
                );
            }
            if pair.len() == 1 {
                row = row.child(div().flex_1().min_w_0());
            }
            grid = grid.child(row);
        }

        div()
            .id("search-syntax-modal-backdrop")
            .absolute()
            .inset_0()
            .bg(pal.modal_scrim)
            .flex()
            .items_center()
            .justify_center()
            .p(spx(20.0))
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.syntax_help_open = false;
                    this.query_input.update(cx, |st, cx| st.focus(window, cx));
                    cx.notify();
                }),
            )
            .child(
                v_flex()
                    .id("search-syntax-modal-card")
                    .w(px(card_w))
                    .max_h(px(max_card_h))
                    .p(spx(14.0))
                    .gap(spx(10.0))
                    .rounded(spx(R_OVERLAY))
                    .bg(pal.overlay_bg)
                    .border_1()
                    .border_color(pal.overlay_border)
                    .shadow(floating_shadows(pal.dark))
                    .overflow_hidden()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .items_center()
                            .justify_between()
                            .gap(spx(8.0))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(spx(6.5))
                                    .items_center()
                                    .child(
                                        lucide_svg("sparkles", scale_dim(15.0))
                                            .text_color(pal.accent_text),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(fpx(TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .text_start_dir()
                                            .truncate()
                                            .child(i18n::tr_zh_fmt(
                                                "检索语法速查（{{count}} 条 · 点击示例一键填入）",
                                                &[("count", &total_items.to_string())],
                                            )),
                                    ),
                            )
                            .child(
                                t3k_button("close-syntax-help", "", BTN_H_COMPACT)
                                    .ghost()
                                    .w(spx(BTN_H_COMPACT))
                                    .px(px(0.0))
                                    .icon(t3k_btn_icon("x"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.syntax_help_open = false;
                                        this.query_input.update(cx, |st, cx| st.focus(window, cx));
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(spx(5.0))
                            .flex_wrap()
                            .children(SYNTAX_TABS.iter().map(|(tid, tlabel)| {
                                let active = self.syntax_tab == *tid;
                                let target = *tid;
                                let tab_text = if *tid == "all" {
                                    format!("{} ({})", i18n::t("common.all"), total_items)
                                } else {
                                    i18n::tr_zh_str(tlabel)
                                };
                                div()
                                    .id(SharedString::from(format!("syn-tab-{tid}")))
                                    .h(spx(27.0))
                                    .px(spx(9.5))
                                    .rounded(spx(R_CONTROL))
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(if active {
                                        pal.accent_soft
                                    } else {
                                        pal.control_track
                                    })
                                    .border_1()
                                    .border_color(if active {
                                        pal.accent_border
                                    } else {
                                        pal.border_hairline
                                    })
                                    .text_size(fpx(TYPE_CAPTION))
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(if active {
                                        pal.accent_text
                                    } else {
                                        pal.text_secondary
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.syntax_tab = target;
                                        cx.notify();
                                    }))
                                    .child(tab_text)
                            })),
                    )
                    .child(
                        div()
                            .id("search-syntax-scroll")
                            .w_full()
                            .h(px(list_h))
                            .overflow_hidden()
                            .child(div().size_full().overflow_y_scrollbar().child(grid)),
                    ),
            )
    }

    /// 历史搜索实时过滤（随当前输入框关键字过滤，支持键盘 ↑/↓/Enter 选择）
    pub(super) fn filtered_history_items(&self) -> Vec<SearchHistoryItem> {
        let kw = self.query.trim().to_lowercase();
        if kw.is_empty() {
            return self.search_history.clone();
        }
        self.search_history
            .iter()
            .filter(|h| h.search.to_lowercase().contains(&kw))
            .cloned()
            .collect()
    }

    /// 历史搜索顶层浮卡 (Alt+Down / Ctrl+H · 实时过滤 + 键盘导航 + 绝不挤占或被结果区遮挡)
    pub(super) fn render_history_popover_overlay(
        &self,
        vp_w: f32,
        vp_h: f32,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rtl = is_rtl();
        let filtered = self.filtered_history_items();
        let active_idx = self.history_active_idx.min(filtered.len().saturating_sub(1));
        let card_w = (vp_w - scale_dim(36.0)).clamp(
            scale_dim(360.0).min((vp_w - 24.0).max(280.0)),
            scale_dim(620.0),
        );
        let max_card_h = (vp_h - scale_dim(116.0)).clamp(
            scale_dim(160.0).min((vp_h - 60.0).max(140.0)),
            scale_dim(340.0),
        );
        let max_body_h = (max_card_h - scale_dim(58.0)).max(scale_dim(80.0));

        div()
            .id("search-hist-popover-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.history_dropdown_open = false;
                    this.query_input.update(cx, |st, cx| st.focus(window, cx));
                    cx.notify();
                }),
            )
            .child(
                v_flex()
                    .id("search-hist-popover-card")
                    .absolute()
                    .top(spx(92.0))
                    .when(!rtl, |d| d.left(spx(14.0)))
                    .when(rtl, |d| d.right(spx(14.0)))
                    .w(px(card_w))
                    .max_h(px(max_card_h))
                    .p(spx(12.0))
                    .gap(spx(8.0))
                    .rounded(spx(R_OVERLAY))
                    .bg(pal.popover_bg)
                    .border_1()
                    .border_color(pal.overlay_border)
                    .shadow(floating_shadows(pal.dark))
                    .overflow_hidden()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .items_center()
                            .justify_between()
                            .gap(spx(8.0))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(spx(6.0))
                                    .items_center()
                                    .child(
                                        lucide_svg("history", scale_dim(14.5))
                                            .text_color(pal.text_secondary),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(fpx(TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .text_start_dir()
                                            .truncate()
                                            .child(i18n::tr_zh_fmt(
                                                "最近搜索历史 ({{count}} 条 · ↑/↓ 选择 · Enter 填入)",
                                                &[("count", &filtered.len().to_string())],
                                            )),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .gap(spx(6.0))
                                    .items_center()
                                    .when(!self.search_history.is_empty(), |row| {
                                        row.child(
                                            t3k_button(
                                                "hist-drop-clear",
                                                i18n::t("common.clear"),
                                                BTN_H_COMPACT,
                                            )
                                            .ghost()
                                            .text_size(fpx(TYPE_CAPTION))
                                            .px(spx(8.0))
                                            .icon(t3k_btn_icon("trash-2"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.clear_all_history(cx);
                                            })),
                                        )
                                    })
                                    .child(
                                        t3k_button("hist-drop-close", "", BTN_H_COMPACT)
                                            .ghost()
                                            .w(spx(BTN_H_COMPACT))
                                            .px(px(0.0))
                                            .icon(t3k_btn_icon("x"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.history_dropdown_open = false;
                                                this.query_input
                                                    .update(cx, |st, cx| st.focus(window, cx));
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .child(if filtered.is_empty() {
                        div()
                            .w_full()
                            .min_w_0()
                            .py(spx(10.0))
                            .text_size(fpx(TYPE_CAPTION))
                            .text_color(pal.text_muted)
                            .text_start_dir()
                            .child(i18n::tr_zh(
                                "暂无匹配的搜索历史，输入关键词停留 1.3 秒或回车执行后自动沉淀",
                            ))
                            .into_any_element()
                    } else {
                        div()
                            .id("search-hist-scroll")
                            .w_full()
                            .max_h(px(max_body_h))
                            .overflow_hidden()
                            .child(
                                h_dir()
                                    .w_full()
                                    .max_h(px(max_body_h))
                                    .overflow_y_scrollbar()
                                    .gap(spx(6.0))
                                    .flex_wrap()
                                    .children(filtered.into_iter().enumerate().map(|(i, h)| {
                                        let is_act = i == active_idx;
                                        let term_apply = h.search.clone();
                                        let term_del = h.search.clone();
                                        h_dir()
                                            .id(SharedString::from(format!("hdrop-{i}")))
                                            .h(spx(28.0))
                                            .max_w(spx(300.0))
                                            .px(spx(8.5))
                                            .rounded(spx(R_CONTROL))
                                            .bg(if is_act {
                                                pal.accent_soft
                                            } else {
                                                pal.surface_elevated
                                            })
                                            .border_1()
                                            .border_color(if is_act {
                                                pal.accent_border
                                            } else {
                                                pal.border_hairline
                                            })
                                            .gap(spx(5.0))
                                            .items_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.category = "all";
                                                this.content_sub_scope = None;
                                                this.apply_syntax_example(&term_apply, window, cx);
                                            }))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(fpx(TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(if is_act {
                                                        pal.accent_text
                                                    } else {
                                                        pal.text_primary
                                                    })
                                                    .child(h.search.clone()),
                                            )
                                            .when(h.search_count > 1, |row| {
                                                row.child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .px(spx(5.0))
                                                        .rounded(spx(R_CHIP))
                                                        .bg(pal.control_track)
                                                        .text_size(fpx(TYPE_CAPTION))
                                                        .text_color(pal.text_muted)
                                                        .child(ltr_isolate(&format!("×{}", h.search_count))),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "hdrop-del-{i}"
                                                    )))
                                                    .flex_shrink_0()
                                                    .size(spx(19.0))
                                                    .rounded(spx(R_CHIP))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .hover(|s| s.bg(pal.wash_strong))
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        |_, _, cx| {
                                                            cx.stop_propagation();
                                                        },
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.remove_history_item(&term_del, cx);
                                                    }))
                                                    .child(
                                                        lucide_svg("x", scale_dim(11.5))
                                                            .text_color(pal.text_muted),
                                                    ),
                                            )
                                    })),
                            )
                            .into_any_element()
                    }),
            )
    }

    /// 搜索首页顶部「温和二选一」风格卡（委托至 prefs_tabs 统一渲染，零重复引导）
    pub(super) fn render_search_home_mode_guide_bar(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        self.render_first_run_style_preset_card(pal, cx)
    }

    /// 空态首页 3 件套（消灭左右空框，单栏全宽舒展：固定常用搜索 + 最近历史气泡 + 就绪与 6 枚语法芯片）
    pub(super) fn render_empty_home_stage(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let ipc_online = is_ipc_connected();
        let total_files = self.total_indexed.max(self.db_stats.total_records);
        let is_building = self.db_stats.indexing
            || self.db_stats.rebuild_in_progress
            || (!self.db_stats.phase.is_empty() && self.db_stats.phase != "idle");

        let ready_subtitle = if !ipc_online {
            i18n::tr_zh("离线本地目录预览模式（经 Tools3000.exe 启动即可解锁全盘百万级 MFT 毫秒检索）")
        } else if is_building {
            let phase_txt = localize_index_phase(&self.db_stats.phase);
            if self.db_stats.current_drive.is_empty() {
                i18n::tr_zh_fmt("全盘 MFT 索引{{phase}}", &[("phase", phase_txt.as_str())])
            } else {
                i18n::tr_zh_fmt(
                    "全盘 MFT 索引{{phase}} · 扫描 {{drive}} 盘",
                    &[
                        ("phase", phase_txt.as_str()),
                        ("drive", self.db_stats.current_drive.as_str()),
                    ],
                )
            }
        } else if total_files > 0 {
            let cnt_s = format_thousands_u64(total_files);
            i18n::tr_zh_fmt(
                "全盘 MFT 实时索引已就绪 · 已收录 {{count}} 项文件与目录（按 Enter 或点击下方快捷标签秒搜）",
                &[("count", cnt_s.as_str())],
            )
        } else {
            i18n::tr_zh("全盘实时索引就绪 · 支持拼音首字母、跨目录斜杠路径、全文穿透与离线科学计算")
        };

        let show_pinned_items = self.settings.show_pinned_items_on_empty;
        let show_pinned = self.settings.show_pinned_on_empty;
        let show_history = self.settings.show_history_on_empty;
        let section_order = normalize_home_section_order(&self.settings.home_section_order);

        let mut home_root = v_flex().size_full().p(spx(18.0)).gap(spx(16.0));
        if let Some(guide_bar) = self.render_search_home_mode_guide_bar(pal, cx) {
            home_root = home_root.child(guide_bar);
        }
        for sec_id in section_order {
            match sec_id.as_str() {
                "pinnedItems" if show_pinned_items => {
                    home_root = home_root
                        .child(self.render_home_pinned_items_section(pal, cx))
                        .child(flat_divider(pal));
                }
                "pinnedSearches" if show_pinned => {
                    home_root = home_root
                        .child(
                            v_flex()
                                .gap(spx(8.0))
                                .child(
                                    h_dir()
                                        .items_center()
                                        .justify_between()
                                        .flex_wrap()
                                        .gap(spx(8.0))
                                        .child(
                                            h_dir()
                                                .gap(spx(6.0))
                                                .items_center()
                                                .child(
                                                    lucide_svg("star", scale_dim(14.0))
                                                        .text_color(pal.accent_text),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(fpx(TYPE_BODY))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .child(i18n::t("search.pinnedSearchesTitle")),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_size(fpx(TYPE_CAPTION))
                                                .text_color(pal.text_muted)
                                                .child(i18n::tr_zh("输入关键词后点顶栏星标即可固定")),
                                        ),
                                )
                                .child(if self.settings.pinned_searches.is_empty() {
                                    h_dir()
                                        .px(spx(12.0))
                                        .py(spx(10.0))
                                        .rounded(spx(R_CARD))
                                        .bg(pal.surface_elevated)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .gap(spx(8.0))
                                        .items_center()
                                        .child(
                                            lucide_svg("bookmark", scale_dim(14.5))
                                                .text_color(pal.text_muted),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_size(fpx(TYPE_CAPTION))
                                                .text_color(pal.text_secondary)
                                                .text_start_dir()
                                                .child(i18n::tr_zh(
                                                    "暂无常用搜索 — 可将高频项目目录、扩展名或全文查询一键固定在此，秒级还原",
                                                )),
                                        )
                                        .into_any_element()
                                } else {
                                    let mut grid = v_flex().gap(spx(8.0)).w_full();
                                    for (row_idx, chunk) in self.settings.pinned_searches.chunks(3).enumerate() {
                                        let mut row = h_dir().gap(spx(8.0)).w_full();
                                        for (col_idx, item) in chunk.iter().enumerate() {
                                            let item_clone = item.clone();
                                            let del_id = item.id.clone();
                                            let sub_meta = {
                                                let mut parts = Vec::new();
                                                if let Some(ref fs) = item.folder_scope {
                                                    parts.push(ltr_isolate(&folder_scope_display_label(fs)).to_string());
                                                }
                                                if let Some(ref cat) = item.category {
                                                    if let Some(spec) =
                                                        SEARCH_CATEGORIES.iter().find(|c| c.id == cat.as_str())
                                                    {
                                                        parts.push(localized_category_label(spec.id, spec.label).to_string());
                                                    }
                                                }
                                                if let Some(ref m) = item.search_mode {
                                                    let ml = match m.as_str() {
                                                        "content" => i18n::tr_zh_str("全文"),
                                                        "both" => i18n::tr_zh_str("混合"),
                                                        _ => i18n::t_str("search.pinnedModeName"),
                                                    };
                                                    parts.push(ml);
                                                }
                                                parts.join(" · ")
                                            };
                                            row = row.child(
                                                h_dir()
                                                    .id(SharedString::from(format!("pin-card-{row_idx}-{col_idx}")))
                                                    .flex_1()
                                                    .min_w_0()
                                                    .px(spx(11.0))
                                                    .py(spx(9.0))
                                                    .rounded(spx(R_CARD))
                                                    .bg(pal.surface_bg)
                                                    .border_1()
                                                    .border_color(pal.border_subtle)
                                                    .gap(spx(8.0))
                                                    .items_center()
                                                    .justify_between()
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(pal.wash))
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        this.apply_pinned_search(&item_clone, window, cx);
                                                    }))
                                                    .child(
                                                        v_flex()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .overflow_hidden()
                                                            .gap(spx(2.5))
                                                            .child(
                                                                div()
                                                                    .text_size(fpx(TYPE_BODY))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .text_color(pal.text_primary)
                                                                    .text_start_dir()
                                                                    .truncate()
                                                                    .child(item.name.clone()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(fpx(TYPE_CAPTION))
                                                                    .text_color(pal.text_muted)
                                                                    .text_start_dir()
                                                                    .truncate()
                                                                    .child(if sub_meta.is_empty() {
                                                                        item.query.clone()
                                                                    } else if item.query.is_empty() {
                                                                        sub_meta
                                                                    } else {
                                                                        format!("{} · {}", item.query, sub_meta)
                                                                    }),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "pin-del-{row_idx}-{col_idx}"
                                                            )))
                                                            .size(spx(21.0))
                                                            .rounded(spx(R_CHIP))
                                                            .flex_shrink_0()
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .hover(|s| s.bg(pal.wash_strong))
                                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                                cx.stop_propagation();
                                                            })
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.remove_pinned_search(&del_id, cx);
                                                            }))
                                                            .child(
                                                                lucide_svg("x", scale_dim(12.5))
                                                                    .text_color(pal.text_muted),
                                                            ),
                                                    ),
                                            );
                                        }
                                        for _ in chunk.len()..3 {
                                            row = row.child(div().flex_1());
                                        }
                                        grid = grid.child(row);
                                    }
                                    grid.into_any_element()
                                }),
                        )
                        .child(flat_divider(pal));
                }
                "history" if show_history => {
                    home_root = home_root
                        .child(
                            v_flex()
                                .gap(spx(8.0))
                                .child(
                                    h_dir()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            h_dir()
                                                .gap(spx(6.0))
                                                .items_center()
                                                .child(
                                                    lucide_svg("history", scale_dim(14.0))
                                                        .text_color(pal.text_secondary),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(fpx(TYPE_BODY))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .child(i18n::tr_zh("最近搜索历史")),
                                                ),
                                        )
                                        .when(!self.search_history.is_empty(), |row| {
                                            row.child(
                                                div()
                                                    .id("home-clear-history")
                                                    .px(spx(8.0))
                                                    .py(spx(2.5))
                                                    .rounded(spx(R_CHIP))
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(pal.wash_strong))
                                                    .text_size(fpx(TYPE_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.clear_all_history(cx);
                                                    }))
                                                    .child(i18n::tr_zh("清空历史")),
                                            )
                                        }),
                                )
                                .child(if self.search_history.is_empty() {
                                    div()
                                        .text_size(fpx(TYPE_CAPTION))
                                        .text_color(pal.text_muted)
                                        .text_start_dir()
                                        .child(i18n::tr_zh(
                                            "暂无历史记录 · 键入关键词停顿 1.3s 或回车打开结果将自动记入",
                                        ))
                                        .into_any_element()
                                } else {
                                    h_dir()
                                        .gap(spx(6.0))
                                        .flex_wrap()
                                        .children(self.search_history.iter().enumerate().map(|(i, h)| {
                                            let term_apply = h.search.clone();
                                            let term_del = h.search.clone();
                                            h_dir()
                                                .id(SharedString::from(format!("home-hist-{i}")))
                                                .h(spx(28.0))
                                                .px(spx(8.5))
                                                .rounded(spx(R_CONTROL))
                                                .bg(pal.surface_bg)
                                                .border_1()
                                                .border_color(pal.border_subtle)
                                                .gap(spx(5.5))
                                                .items_center()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(pal.wash))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.apply_syntax_example(&term_apply, window, cx);
                                                }))
                                                .child(
                                                    lucide_svg("clock", scale_dim(12.5))
                                                        .text_color(pal.text_muted),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(fpx(TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_primary)
                                                        .child(h.search.clone()),
                                                )
                                                .when(h.search_count > 1, |r| {
                                                    r.child(
                                                        div()
                                                            .px(spx(5.0))
                                                            .rounded(spx(R_CHIP))
                                                            .bg(pal.control_track)
                                                            .text_size(fpx(TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child(ltr_isolate(&format!("×{}", h.search_count))),
                                                    )
                                                })
                                                .child(
                                                    div()
                                                        .id(SharedString::from(format!("home-hist-del-{i}")))
                                                        .size(spx(19.0))
                                                        .rounded(spx(R_CHIP))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .hover(|s| s.bg(pal.wash_strong))
                                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                            cx.stop_propagation();
                                                        })
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.remove_history_item(&term_del, cx);
                                                        }))
                                                        .child(
                                                            lucide_svg("x", scale_dim(11.5))
                                                                .text_color(pal.text_muted),
                                                        ),
                                                )
                                        }))
                                        .into_any_element()
                                }),
                        )
                        .child(flat_divider(pal));
                }
                _ => {}
            }
        }

        home_root
            // 3. 就绪统计与 6 枚一键填入快捷语法示例芯片
            .child(
                v_flex()
                    .gap(spx(10.0))
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(spx(8.0))
                            .child(
                                h_dir()
                                    .gap(spx(6.0))
                                    .items_center()
                                    .child(
                                        lucide_svg("zap", scale_dim(14.0))
                                            .text_color(pal.accent_text),
                                    )
                                    .child(
                                        div()
                                            .text_size(fpx(TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::tr_zh("快捷检索示例")),
                                    ),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .text_size(fpx(TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .text_start_dir()
                                    .truncate()
                                    .child(ready_subtitle),
                            ),
                    )
                    .child(
                        h_dir()
                            .gap(spx(8.0))
                            .flex_wrap()
                            .children(HOME_QUICK_EXAMPLES.iter().enumerate().map(|(i, (ex, desc))| {
                                let syntax = *ex;
                                h_dir()
                                    .id(SharedString::from(format!("home-ex-{i}")))
                                    .px(spx(10.5))
                                    .py(spx(6.5))
                                    .rounded(spx(R_CONTROL))
                                    .bg(pal.surface_bg)
                                    .border_1()
                                    .border_color(pal.border_subtle)
                                    .gap(spx(6.5))
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.apply_syntax_example(syntax, window, cx);
                                    }))
                                    .child(
                                        div()
                                            .text_size(fpx(TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.accent_text)
                                            .child(ltr_isolate(ex)),
                                    )
                                    .child(
                                        div()
                                            .text_size(fpx(TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh(desc)),
                                    )
                            })),
                    ),
            )
            // 极简可发现性提示条：当隐藏了任意启动页模块时提供一键直达与自定义入口
            .when(!show_pinned_items || !show_pinned || !show_history, |root| {
                root.child(
                    h_dir()
                        .pt(spx(2.0))
                        .gap(spx(8.0))
                        .items_center()
                        .flex_wrap()
                        .when(!show_pinned, |row| {
                            row.child(
                                h_dir()
                                    .id("home-quick-open-pinned")
                                    .h(spx(26.0))
                                    .px(spx(9.0))
                                    .gap(spx(5.0))
                                    .rounded(spx(5.0))
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.history_dropdown_open = false;
                                        this.prefs_drawer_open = false;
                                        this.pinned_popover_open = true;
                                        cx.notify();
                                    }))
                                    .child(
                                        lucide_svg("star", scale_dim(12.0))
                                            .text_color(pal.text_muted),
                                    )
                                    .child(
                                        div()
                                            .text_size(fpx(TYPE_CAPTION))
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh("常用搜索")),
                                    ),
                            )
                        })
                        .when(!show_history, |row| {
                            row.child(
                                h_dir()
                                    .id("home-quick-open-history")
                                    .h(spx(26.0))
                                    .px(spx(9.0))
                                    .gap(spx(5.0))
                                    .rounded(spx(5.0))
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.pinned_popover_open = false;
                                        this.prefs_drawer_open = false;
                                        this.history_dropdown_open = true;
                                        this.fetch_search_history(cx);
                                        cx.notify();
                                    }))
                                    .child(
                                        lucide_svg("history", scale_dim(12.0))
                                            .text_color(pal.text_muted),
                                    )
                                    .child(
                                        div()
                                            .text_size(fpx(TYPE_CAPTION))
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh("搜索历史")),
                                    ),
                            )
                        })
                        .child(
                            h_dir()
                                .id("home-quick-custom-display")
                                .h(spx(26.0))
                                .px(spx(8.0))
                                .gap(spx(4.5))
                                .rounded(spx(5.0))
                                .items_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(pal.wash_strong))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_prefs_drawer(Some("view"), cx);
                                }))
                                .child(
                                    lucide_svg("sliders-horizontal", scale_dim(11.5))
                                        .text_color(pal.text_muted),
                                )
                                .child(
                                    div()
                                        .text_size(fpx(TYPE_CAPTION))
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh("自定义首页显示")),
                                ),
                        ),
                )
            })
            .overflow_y_scrollbar()
    }

    /// 16 项完整右键上下文菜单浮层（自动翻转、安全区夹紧、矮窗精确整行对齐 + 常驻纤细滚条）
    pub(super) fn render_context_menu_overlay(
        &self,
        menu: &ContextMenuState,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rtl = is_rtl();
        let hit = menu.hit.clone();
        let is_file = hit.result_type == "file";
        let is_shortcut = hit.result_type == "shortcut";
        let is_local_file = is_file || is_shortcut;
        let is_app = hit.result_type == "app";
        let is_cmd = hit.result_type == "command";
        let is_bm = hit.result_type == "bookmark";
        let is_disk = is_local_file || is_app;
        let is_img = is_file && !hit.is_dir && is_pinnable_image_name(&hit.name);
        let can_admin = can_run_as_admin_hit(&hit);
        let can_scope_folder = is_disk && Self::resolve_hit_scope_folder(&hit).is_some();

        let scroll_sig = (
            hit.path.clone(),
            menu.x.round() as i32,
            menu.y.round() as i32,
        );
        {
            let mut key_guard = self.context_menu_scroll_key.borrow_mut();
            if key_guard.as_ref() != Some(&scroll_sig) {
                *key_guard = Some(scroll_sig);
                self.context_menu_scroll_handle
                    .set_offset(gpui_kit::point(px(0.0), px(0.0)));
            }
        }

        let row_h = scale_dim(CTX_MENU_ROW_H).round();
        let row_gap = scale_dim(CTX_MENU_ROW_GAP).round();
        let pad_y_each = scale_dim(CTX_MENU_LIST_PAD_Y_EACH).round();
        let header_row_h = scale_dim(CTX_MENU_HEADER_H).round();

        let open_label = if is_cmd {
            i18n::tr_zh("运行系统命令")
        } else if is_app {
            i18n::tr_zh("启动应用程序")
        } else if is_shortcut {
            i18n::tr_zh("打开快捷方式")
        } else if is_bm {
            i18n::tr_zh("在浏览器中打开")
        } else if hit.is_dir {
            i18n::tr_zh("打开文件夹")
        } else {
            i18n::tr_zh("打开文件")
        };

        let copy_path_label = if is_cmd {
            i18n::tr_zh("复制命令文本")
        } else if is_bm {
            i18n::tr_zh("复制书签链接")
        } else {
            i18n::tr_zh("复制完整路径")
        };

        // 严格等高菜单项原语（分组边界使用零额外高度的顶部发丝线，保障整行对齐误差 = 0px）
        let menu_row = |id: &'static str,
                        icon: &'static str,
                        label: SharedString,
                        shortcut: &str,
                        group_sep: bool| {
            let tip_label = label.clone();
            h_dir()
                .id(id)
                .relative()
                .w_full()
                .h(px(row_h))
                .flex_shrink_0()
                .px(spx(9.0))
                .rounded(spx(R_CONTROL))
                .gap(spx(8.0))
                .items_center()
                .justify_between()
                .cursor_pointer()
                .hover(|s| s.bg(pal.wash_strong))
                .tooltip(move |w, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(tip_label.clone()).build(w, cx)
                })
                .when(group_sep, |row| {
                    row.child(
                        div()
                            .absolute()
                            .top(px(-1.0))
                            .left(spx(6.0))
                            .right(spx(6.0))
                            .h(px(1.0))
                            .bg(pal.border_hairline),
                    )
                })
                .child(
                    h_dir()
                        .flex_1()
                        .gap(spx(8.0))
                        .items_center()
                        .min_w_0()
                        .child(lucide_svg(icon, scale_dim(13.5)).text_color(pal.text_secondary))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(fpx(TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_primary)
                                .text_start_dir()
                                .truncate()
                                .child(label),
                        ),
                )
                .when(!shortcut.is_empty(), |r| {
                    r.child(div().flex_shrink_0().child(menu_shortcut_hint(shortcut, pal)))
                })
        };

        let preview_hk = self.settings.preview_shortcut.clone();
        let mut items: Vec<gpui_kit::AnyElement> = Vec::with_capacity(18);

        // 1. 打开
        let h1 = hit.clone();
        items.push(
            menu_row("ctx-open", "external-link", open_label, "Enter", false)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.context_menu = None;
                    this.open_hit(h1.clone(), false, window, cx);
                }))
                .into_any_element(),
        );

        // 2. 打开所在文件夹
        if is_disk {
            let h2 = hit.clone();
            items.push(
                menu_row(
                    "ctx-folder",
                    "folder-open",
                    i18n::tr_zh("打开所在文件夹"),
                    "Ctrl+Enter",
                    false,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.context_menu = None;
                    this.open_hit(h2.clone(), true, window, cx);
                }))
                .into_any_element(),
            );
        }

        // 2a. 固定到启动页 / 取消固定 + 编辑名称与启动关键词 (#342 + #215)
        let already_pinned = self.is_hit_pinned_to_home(&hit);
        let h_pin = hit.clone();
        items.push(
            menu_row(
                if already_pinned {
                    "ctx-unpin-home"
                } else {
                    "ctx-pin-home"
                },
                if already_pinned { "pin-off" } else { "pin" },
                if already_pinned {
                    i18n::tr_zh("从启动页取消固定")
                } else {
                    i18n::tr_zh("固定到启动页")
                },
                "",
                false,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.context_menu = None;
                if already_pinned {
                    this.unpin_target_from_home(&h_pin.path, cx);
                } else {
                    this.pin_hit_to_home(&h_pin, cx);
                }
            }))
            .into_any_element(),
        );
        if already_pinned {
            let h_edit_kw = hit.clone();
            items.push(
                menu_row(
                    "ctx-edit-pin-kw",
                    "pencil",
                    i18n::tr_zh("编辑名称与启动关键词..."),
                    "",
                    false,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.context_menu = None;
                    this.open_pinned_item_editor_for_hit(&h_edit_kw, window, cx);
                }))
                .into_any_element(),
            );
        }

        // 2b. 在此文件夹 / 所在文件夹内搜索 (Ctrl+Shift+F)
        if can_scope_folder {
            let h_scope = hit.clone();
            let scope_lbl = if hit.is_dir {
                i18n::tr_zh("在此文件夹内搜索")
            } else {
                i18n::tr_zh("在所在文件夹内搜索")
            };
            items.push(
                menu_row("ctx-scope-folder", "search", scope_lbl, "Ctrl+Shift+F", false)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.context_menu = None;
                        this.scope_to_hit_folder(&h_scope, window, cx);
                    }))
                    .into_any_element(),
            );
        }

        // 3. QuickLook 快速预览（动态展示用户真实 previewShortcut，无硬编码）
        if is_local_file && !hit.is_dir {
            let h3 = hit.clone();
            let hk_label = if preview_hk.trim().is_empty() {
                "Space".to_string()
            } else {
                preview_hk
            };
            items.push(
                menu_row(
                    "ctx-quicklook",
                    "eye",
                    i18n::tr_zh("QuickLook 快速预览"),
                    &hk_label,
                    false,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    this.quick_look_hit(&h3, true, cx);
                }))
                .into_any_element(),
            );
        }

        // 4. 用记事本编辑
        if is_file && !hit.is_dir {
            let h4 = hit.clone();
            items.push(
                menu_row("ctx-notepad", "file-text", i18n::tr_zh("用记事本编辑"), "", false)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.context_menu = None;
                        this.open_hit_with_notepad(h4.clone(), window, cx);
                    }))
                    .into_any_element(),
            );
        }

        // 5 & 6 & 7. 重命名、占用解锁、排除文件夹与同类型文件 (#181)
        if is_local_file {
            let h5 = hit.clone();
            items.push(
                menu_row("ctx-rename", "pencil", i18n::tr_zh("重命名"), "F2", false)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.start_rename_hit(h5.clone(), window, cx);
                    }))
                    .into_any_element(),
            );
            let h6 = hit.clone();
            items.push(
                menu_row(
                    "ctx-locksmith",
                    "lock-open",
                    i18n::tr_zh("查看文件占用与解锁"),
                    "",
                    false,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    this.open_hit_file_locksmith(&h6, cx);
                }))
                .into_any_element(),
            );
            let h7 = hit.clone();
            let ex_lbl = if hit.is_dir {
                i18n::tr_zh("从搜索中排除此文件夹")
            } else {
                i18n::tr_zh("排除所在文件夹")
            };
            items.push(
                menu_row("ctx-exclude", "trash-2", ex_lbl, "", false)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.exclude_hit_folder(&h7, cx);
                    }))
                    .into_any_element(),
            );
            if let Some((_, file_excl_lbl)) = resolve_hit_file_exclusion_rule(&hit) {
                let h7_file = hit.clone();
                items.push(
                    menu_row(
                        "ctx-exclude-file-type",
                        "filter-x",
                        SharedString::from(file_excl_lbl),
                        "",
                        false,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.exclude_hit_file_type(&h7_file, cx);
                    }))
                    .into_any_element(),
                );
            }
        }

        // 7b. 书签精细排除（按书签文件夹 / 按浏览器来源）
        if is_bm {
            if let Some(folder) = hit.bookmark_folder.clone() {
                let rule = if let Some(ref br) = hit.browser_source {
                    format!("{br}:{folder}")
                } else {
                    folder.clone()
                };
                let lbl = i18n::tr_zh_fmt(
                    "排除书签文件夹「{{folder}}」",
                    &[("folder", folder.as_str())],
                );
                items.push(
                    menu_row("ctx-bm-exclude-folder", "folder-minus", lbl, "", false)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.exclude_bookmark_folder_rule(rule.clone(), cx);
                        }))
                        .into_any_element(),
                );
            }
            if let Some(browser) = hit.browser_source.clone() {
                let lbl = i18n::tr_zh_fmt(
                    "隐藏来自「{{browser}}」的全部书签",
                    &[("browser", browser.as_str())],
                );
                items.push(
                    menu_row("ctx-bm-exclude-browser", "eye-off", lbl, "", false)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            if !this
                                .settings
                                .excluded_bookmark_browsers
                                .iter()
                                .any(|b| b.eq_ignore_ascii_case(&browser))
                            {
                                this.toggle_excluded_bookmark_browser(&browser, cx);
                            }
                        }))
                        .into_any_element(),
                );
            }
        }

        // 8. 图片屏幕贴图
        if is_img {
            let h8 = hit.clone();
            items.push(
                menu_row("ctx-pin-img", "pin", i18n::tr_zh("图片屏幕贴图"), "Ctrl+T", false)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.pin_hit_image(&h8, cx);
                    }))
                    .into_any_element(),
            );
        }

        // 9. 以管理员身份运行
        if can_admin {
            let h9 = hit.clone();
            items.push(
                menu_row(
                    "ctx-admin",
                    "shield",
                    i18n::tr_zh("以管理员身份运行"),
                    "Ctrl+Shift+Enter",
                    false,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.context_menu = None;
                    this.open_hit_as_admin(h9.clone(), window, cx);
                }))
                .into_any_element(),
            );
        }

        // 10 ~ 13. 复制分组（首项附带零高度发丝顶线）
        let mut copy_group_started = false;
        if is_disk {
            let h10 = hit.clone();
            items.push(
                menu_row(
                    "ctx-copy-file",
                    "clipboard-list",
                    i18n::tr_zh("复制文件实体"),
                    "Ctrl+C",
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    this.copy_hit_file_entity(&h10, cx);
                }))
                .into_any_element(),
            );
            copy_group_started = true;
        }
        let h11 = hit.clone();
        items.push(
            menu_row(
                "ctx-copy-path",
                "copy",
                copy_path_label,
                if is_disk { "Ctrl+Shift+C" } else { "Ctrl+C" },
                !copy_group_started,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.context_menu = None;
                this.copy_hit_path(&h11, cx);
            }))
            .into_any_element(),
        );
        let h12 = hit.clone();
        items.push(
            menu_row("ctx-copy-name", "file", i18n::tr_zh("复制文件名"), "", false)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    this.copy_text(h12.name.clone(), i18n::tr_zh_str("已复制文件名到剪贴板"), cx);
                }))
                .into_any_element(),
        );
        if is_disk && !hit.parent_dir.is_empty() {
            let h13 = hit.clone();
            items.push(
                menu_row("ctx-copy-parent", "folder", i18n::tr_zh("复制父目录路径"), "", false)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.copy_text(
                            h13.parent_dir.clone(),
                            i18n::tr_zh_str("已复制父目录路径到剪贴板"),
                            cx,
                        );
                    }))
                    .into_any_element(),
            );
        }

        // 14 & 15. Windows 原生右键菜单 + 属性分组
        if is_disk {
            let h14 = hit.clone();
            let h15 = hit.clone();
            let shell_hk = i18n::tr_zh_str("Shift+右键");
            items.push(
                menu_row(
                    "ctx-shell-menu",
                    "app-window",
                    i18n::tr_zh("Windows 原生右键菜单"),
                    &shell_hk,
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    this.show_hit_shell_context_menu(&h14, false, cx);
                }))
                .into_any_element(),
            );
            items.push(
                menu_row("ctx-props", "info", i18n::tr_zh("属性"), "Alt+Enter", false)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.show_hit_properties(&h15, cx);
                    }))
                    .into_any_element(),
            );
        }

        let (raw_vp_w, raw_vp_h) = self.last_viewport_size;
        let vp_w = if raw_vp_w.is_finite() && raw_vp_w >= 240.0 {
            raw_vp_w
        } else {
            (self.last_available_table_w + SCROLLBAR_GUTTER_W).max(640.0)
        };
        let vp_h = if raw_vp_h.is_finite() && raw_vp_h >= 240.0 {
            raw_vp_h
        } else {
            (self.estimated_table_h + scale_dim(166.0)).max(480.0)
        };
        let layout = compute_search_context_menu_layout(
            menu.x,
            menu.y,
            vp_w,
            vp_h,
            items.len(),
            row_h,
            row_gap,
            pad_y_each * 2.0,
            header_row_h,
            scale_dim(TITLEBAR_H) + scale_dim(CTX_MENU_SAFE_PAD_Y),
            scale_dim(STATUSBAR_H) + scale_dim(CTX_MENU_SAFE_PAD_Y),
            scale_dim(CTX_MENU_MIN_W),
            scale_dim(CTX_MENU_MAX_W),
            scale_dim(CTX_MENU_EDGE_MARGIN),
            rtl,
        );

        let scroll_body = render_floating_menu_scroll_body(
            "search-ctx-menu-scroll",
            "search-ctx-menu-scrollbar",
            &self.context_menu_scroll_handle,
            layout.list_h,
            layout.scrollable,
            scale_dim(5.0),
            pad_y_each,
            row_gap,
            rtl,
            items,
        );

        div()
            .id("search-ctx-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                this.context_menu = None;
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, _, _, cx| {
                this.context_menu = None;
                cx.notify();
            }))
            .child(
                v_flex()
                    .id("search-ctx-menu-card")
                    .absolute()
                    .left(px(layout.x))
                    .top(px(layout.y))
                    .w(px(layout.width))
                    .h(px(layout.panel_h))
                    .rounded(spx(R_OVERLAY))
                    .bg(pal.popover_bg)
                    .border_1()
                    .border_color(pal.overlay_border)
                    .shadow(floating_shadows(pal.dark))
                    .overflow_hidden()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    // 固定文件名表头（滚动菜单时始终保留当前目标上下文）
                    .child(
                        div()
                            .w_full()
                            .h(px(layout.header_h))
                            .flex_shrink_0()
                            .px(spx(10.0))
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .text_size(fpx(TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_muted)
                                    .text_start_dir()
                                    .truncate()
                                    .child(hit.name.clone()),
                            ),
                    )
                    .child(flat_divider(pal))
                    // 内层物理分层定高滚动体（严格遵守 Rule 5：永不在 .absolute() 节点链滚条）
                    .child(scroll_body),
            )
    }

    /// 右侧可折叠 Live Inspector 实时检视区
    pub(super) fn render_inspector_panel(
        &self,
        selected_hit: Option<SearchHit>,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rtl = is_rtl();
        v_flex()
            .w(spx(312.0))
            .h_full()
            .flex_shrink_0()
            .min_h_0()
            .rounded(spx(R_CARD))
            .bg(pal.paper_bg)
            .border_1()
            .border_color(pal.border_subtle)
            .overflow_hidden()
            .justify_between()
            .when_some(selected_hit, |card, hit| {
                let (_, _, cat_zh) = visual_for_category(hit.category, pal.dark);
                let is_image_file = !hit.is_dir && is_pinnable_image_name(&hit.name);
                let is_disk_item = hit.result_type != "bookmark" && hit.result_type != "command";
                let keywords = self.highlight_keywords.clone();
                card.child(
                    v_flex()
                        .flex_1()
                        .min_h_0()
                        // 精炼文件头
                        .child(
                            v_flex()
                                .flex_shrink_0()
                                .p(spx(14.0))
                                .items_center()
                                .gap(spx(6.5))
                                .child(self.render_hit_icon(&hit, 38.0, 20.0, pal))
                                .child(
                                    div()
                                        .w_full()
                                        .text_center()
                                        .text_size(fpx(TYPE_BODY))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_primary)
                                        .truncate()
                                        .child(hit.name.clone()),
                                )
                                .child(
                                    h_dir()
                                        .gap(spx(5.0))
                                        .flex_wrap()
                                        .justify_center()
                                        .child(
                                            div()
                                                .px(spx(7.5))
                                                .py(spx(1.5))
                                                .rounded(spx(R_CHIP))
                                                .bg(pal.control_track)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .text_size(fpx(TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .child(ltr_isolate(&hit.ext_label)),
                                        )
                                        .child(
                                            div()
                                                .px(spx(7.5))
                                                .py(spx(1.5))
                                                .rounded(spx(R_CHIP))
                                                .bg(pal.surface_elevated)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .text_size(fpx(TYPE_CAPTION))
                                                .text_color(pal.text_secondary)
                                                .child(cat_zh),
                                        )
                                        .when(hit.run_count > 0, |r| {
                                            r.child(
                                                div()
                                                    .px(spx(7.0))
                                                    .py(spx(1.5))
                                                    .rounded(spx(R_CHIP))
                                                    .bg(pal.accent_soft)
                                                    .border_1()
                                                    .border_color(pal.accent_border)
                                                    .text_size(fpx(TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.accent_text)
                                                    .child(i18n::tr_zh_fmt(
                                                        "打开 {{count}} 次",
                                                        &[("count", &hit.run_count.to_string())],
                                                    )),
                                            )
                                        }),
                                ),
                        )
                        .child(flat_divider(pal))
                        // 完整路径、多条全文摘录（最多 5 条，每条 L{line} 点击即复制）与真实时间元信息
                        .child(
                            v_flex()
                                .flex_1()
                                .min_h_0()
                                .p(spx(12.0))
                                .gap(spx(10.0))
                                .child(
                                    v_flex()
                                        .gap(spx(4.5))
                                        .child(
                                            div()
                                                .text_size(fpx(TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_muted)
                                                .text_start_dir()
                                                .child(i18n::tr_zh("完整路径")),
                                        )
                                        .child(
                                            div()
                                                .p(spx(8.5))
                                                .rounded(spx(R_CONTROL))
                                                .bg(pal.surface_elevated)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .text_size(fpx(TYPE_CAPTION))
                                                .text_color(pal.text_secondary)
                                                .child(render_highlighted_text(
                                                    ltr_isolate(&hit.path).to_string(),
                                                    &keywords,
                                                    pal,
                                                )),
                                        ),
                                )
                                .when(!hit.snippets.is_empty(), |col| {
                                    let snip_count = hit.snippets.len();
                                    col.child(
                                        v_flex()
                                            .gap(spx(5.5))
                                            .child(
                                                div()
                                                    .text_size(fpx(TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_muted)
                                                    .text_start_dir()
                                                    .child(i18n::tr_zh_fmt(
                                                        "全文命中摘录（{{count}} 条 · 点击行号复制）",
                                                        &[("count", &snip_count.to_string())],
                                                    )),
                                            )
                                            .children(hit.snippets.iter().enumerate().map(
                                                |(si, snip)| {
                                                    let line_copy = snip.line_content.clone();
                                                    let line_no = snip.line_number;
                                                    h_dir()
                                                        .id(SharedString::from(format!(
                                                            "insp-snip-{si}"
                                                        )))
                                                        .relative()
                                                        .px(spx(9.5))
                                                        .py(spx(6.5))
                                                        .rounded(spx(R_CONTROL))
                                                        .bg(pal.wash)
                                                        .border_1()
                                                        .border_color(pal.border_hairline)
                                                        .gap(spx(7.0))
                                                        .items_start()
                                                        .cursor_pointer()
                                                        .hover(|s| s.bg(pal.wash_strong))
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                let ln_s = line_no.to_string();
                                                                this.copy_text(
                                                                    line_copy.clone(),
                                                                    i18n::tr_zh_fmt_str(
                                                                        "已复制第 L{{line}} 行内容",
                                                                        &[("line", ln_s.as_str())],
                                                                    ),
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(
                                                            div()
                                                                .absolute()
                                                                .when(!rtl, |d| d.left(px(0.0)))
                                                                .when(rtl, |d| d.right(px(0.0)))
                                                                .top(spx(5.0))
                                                                .bottom(spx(5.0))
                                                                .w(px(2.5))
                                                                .rounded(px(99.0))
                                                                .bg(pal.accent),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_shrink_0()
                                                                .px(spx(5.5))
                                                                .py(spx(1.5))
                                                                .rounded(spx(R_CHIP))
                                                                .bg(pal.accent_soft)
                                                                .text_size(fpx(TYPE_CAPTION))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.accent_text)
                                                                .child(ltr_isolate(&format!("L{line_no}"))),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .overflow_hidden()
                                                                .text_size(fpx(TYPE_CAPTION))
                                                                .text_color(pal.text_primary)
                                                                .text_start_dir()
                                                                .child(render_highlighted_text(
                                                                    snip.line_content.clone(),
                                                                    &keywords,
                                                                    pal,
                                                                )),
                                                        )
                                                },
                                            )),
                                    )
                                })
                                .child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .gap(spx(8.0))
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .p(spx(8.5))
                                                .rounded(spx(R_CONTROL))
                                                .bg(pal.surface_elevated)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .gap(spx(2.5))
                                                .child(
                                                    div()
                                                        .text_size(fpx(TYPE_CAPTION))
                                                        .text_color(pal.text_muted)
                                                        .text_start_dir()
                                                        .child(i18n::tr_zh("体积")),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(fpx(TYPE_CAPTION))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .text_start_dir()
                                                        .truncate()
                                                        .child(ltr_isolate(&format_size(
                                                            hit.size_bytes,
                                                            hit.is_dir,
                                                            &hit.result_type,
                                                        ))),
                                                ),
                                        )
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .p(spx(8.5))
                                                .rounded(spx(R_CONTROL))
                                                .bg(pal.surface_elevated)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .gap(spx(2.5))
                                                .child(
                                                    div()
                                                        .text_size(fpx(TYPE_CAPTION))
                                                        .text_color(pal.text_muted)
                                                        .text_start_dir()
                                                        .child(i18n::tr_zh("修改时间")),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(fpx(TYPE_CAPTION))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .text_start_dir()
                                                        .truncate()
                                                        .child(ltr_isolate(&hit.modified_label)),
                                                ),
                                        ),
                                )
                                .when(hit.created_label != "—", |col| {
                                    col.child(
                                        h_dir()
                                            .px(spx(8.5))
                                            .py(spx(6.5))
                                            .rounded(spx(R_CONTROL))
                                            .bg(pal.surface_elevated)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .justify_between()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_size(fpx(TYPE_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::tr_zh("创建时间")),
                                            )
                                            .child(
                                                div()
                                                    .text_size(fpx(TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(ltr_isolate(&hit.created_label)),
                                            ),
                                    )
                                })
                                .overflow_y_scrollbar(),
                        ),
                )
                // 底部全功能动作矩阵
                .child(
                    v_flex()
                        .flex_shrink_0()
                        .child(flat_divider(pal))
                        .child(
                            v_flex()
                                .p(spx(10.0))
                                .gap(spx(5.5))
                                .child(
                                    h_dir()
                                        .gap(spx(5.5))
                                        .child(
                                            t3k_button("insp-open", i18n::tr_zh("立即打开"), BTN_H_STANDARD)
                                                .primary()
                                                .flex_1()
                                                .min_w_0()
                                                .px(spx(10.0))
                                                .icon(t3k_btn_icon("external-link"))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.open_selected(false, window, cx);
                                                })),
                                        )
                                        .when(is_disk_item, |row| {
                                            row.child(
                                                t3k_button("insp-quicklook", i18n::tr_zh("快速预览"), BTN_H_STANDARD)
                                                    .outline()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .px(spx(10.0))
                                                    .icon(t3k_btn_icon("eye"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.quick_look_selected(true, cx);
                                                    })),
                                            )
                                        }),
                                )
                                .child(
                                    h_dir()
                                        .gap(spx(5.5))
                                        .when(is_disk_item, |row| {
                                            row.child(
                                                t3k_button("insp-reveal", i18n::tr_zh("定位目录"), BTN_H_COMPACT)
                                                    .outline()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .px(spx(9.0))
                                                    .icon(t3k_btn_icon("folder-open"))
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.open_selected(true, window, cx);
                                                    })),
                                            )
                                        })
                                        .child(
                                            t3k_button("insp-copy-path", i18n::tr_zh("复制路径"), BTN_H_COMPACT)
                                                .outline()
                                                .flex_1()
                                                .min_w_0()
                                                .px(spx(9.0))
                                                .icon(t3k_btn_icon("copy"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.copy_selected_path(cx);
                                                })),
                                        ),
                                )
                                .when(is_disk_item, |col| {
                                    col.child(
                                        h_dir()
                                            .gap(spx(5.5))
                                            .child(
                                                t3k_button("insp-copy-file", i18n::tr_zh("复制文件"), BTN_H_COMPACT)
                                                    .outline()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .px(spx(9.0))
                                                    .icon(t3k_btn_icon("file"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.copy_selected_file_entity(cx);
                                                    })),
                                            )
                                            .child(
                                                t3k_button("insp-rename", i18n::tr_zh("重命名"), BTN_H_COMPACT)
                                                    .outline()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .px(spx(9.0))
                                                    .icon(t3k_btn_icon("pencil"))
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.start_rename_selected(window, cx);
                                                    })),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .gap(spx(5.5))
                                            .when(!hit.is_dir, |row| {
                                                row.child(
                                                    t3k_button("insp-notepad", i18n::tr_zh("记事本编辑"), BTN_H_COMPACT)
                                                        .outline()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .px(spx(9.0))
                                                        .icon(t3k_btn_icon("file-text"))
                                                        .on_click(cx.listener(
                                                            |this, _, window, cx| {
                                                                this.open_selected_with_notepad(
                                                                    window, cx,
                                                                );
                                                            },
                                                        )),
                                                )
                                            })
                                            .child(
                                                t3k_button("insp-props", i18n::tr_zh("属性"), BTN_H_COMPACT)
                                                    .outline()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .px(spx(9.0))
                                                    .icon(t3k_btn_icon("info"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.show_selected_properties(cx);
                                                    })),
                                            ),
                                    )
                                })
                                .when(is_image_file, |col| {
                                    col.child(
                                        t3k_button("insp-pin-image", i18n::tr_zh("一键屏幕贴图"), BTN_H_COMPACT)
                                            .outline()
                                            .w_full()
                                            .text_size(fpx(TYPE_CAPTION))
                                            .px(spx(10.0))
                                            .icon(t3k_btn_icon("pin"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.pin_selected_image(cx);
                                            })),
                                    )
                                }),
                        ),
                )
            })
            .when(!self.has_any_rows(), |card| {
                card.items_center().justify_center().p(spx(16.0)).child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .gap(spx(8.0))
                        .child(
                            lucide_svg("compass", scale_dim(23.0)).text_color(pal.text_muted),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_center()
                                .text_size(fpx(TYPE_CAPTION))
                                .text_color(pal.text_muted)
                                .child(i18n::tr_zh(
                                    "选中任意检索结果\n即可检视元信息、全文摘录与快捷动作",
                                )),
                        ),
                )
            })
    }
}
