use super::*;

impl TranslatorAppView {
    pub(super) fn render_titlebar(
        &self,
        pal: GpuiPalette,
        vp_w: Pixels,
        compact_titlebar: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rtl = is_rtl();
        let watch_on = self.clipboard_watch.enabled;
        let pin_on = self.always_on_top;
        let drawer_on = self.drawer_open;
        let vocab_count = self.vocab_items.len();

        let watch_tip = if watch_on {
            i18n::t_or(
                "",
                "剪贴板自动监听已开启（点击关闭）",
                "Clipboard auto-watch ON (click to pause)",
            )
        } else {
            i18n::t_or(
                "",
                "开启剪贴板自动监听：复制文本自动填入并翻译",
                "Watch clipboard: auto-translate newly copied text",
            )
        };
        let pin_tip = if pin_on {
            i18n::t_or("", "取消窗口置顶", "Unpin window from top")
        } else {
            i18n::t_or("", "窗口置顶（始终保持在最前）", "Pin window always on top")
        };
        let drawer_tip = if drawer_on {
            i18n::t_or("", "收起历史与生词本抽屉", "Hide history & vocab drawer")
        } else {
            i18n::t_or("", "展开历史与生词本抽屉", "Show history & vocab drawer")
        };

        TitleBar::new()
            .h(px(TITLEBAR_H))
            .bg(pal.titlebar_bg)
            .border_0()
            .child(
                titlebar_safe_content_row(vp_w)
                    .gap(px(8.0))
                    .when(!rtl, |d| d.pr(px(6.0)))
                    .when(rtl, |d| d.pl(px(6.0)))
                    // 左侧：品牌标识 + 翻译工作台 + 场景预设紧凑芯片条
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .items_center()
                            .gap(px(8.0))
                            .child(tools3000_brand_logo(17.0))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(crate::typography::fpx(TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(i18n::t_or("", "翻译工作台", "Translator")),
                            )
                            .when(!compact_titlebar, |row| {
                                row.child(
                                    titlebar_clickable(
                                        h_dir()
                                            .p(px(2.0))
                                            .rounded(px(R_CONTROL))
                                            .bg(pal.control_track)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .gap(px(2.0))
                                            .items_center()
                                            .children(TITLEBAR_PROMPT_PRESETS.iter().map(|pre| {
                                                let active = self
                                                    .prompt_preset
                                                    .eq_ignore_ascii_case(pre.id);
                                                let pid = pre.id;
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "tr-win-preset-{pid}"
                                                    )))
                                                    .h(px(20.0))
                                                    .px(px(7.0))
                                                    .rounded(px(R_CHIP))
                                                    .flex()
                                                    .items_center()
                                                    .cursor_pointer()
                                                    .bg(if active {
                                                        pal.surface_bg
                                                    } else {
                                                        gpui_kit::transparent_black()
                                                    })
                                                    .when(active, |el| {
                                                        el.border_1()
                                                            .border_color(pal.border_subtle)
                                                            .shadow(pill_shadows(pal.dark))
                                                    })
                                                    .when(!active, |el| {
                                                        el.hover(|s| s.bg(pal.wash))
                                                    })
                                                    .text_size(crate::typography::fpx(TYPE_CAPTION))
                                                    .font_weight(if active {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::MEDIUM
                                                    })
                                                    .text_color(if active {
                                                        pal.accent_text
                                                    } else {
                                                        pal.text_muted
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.prompt_preset = pid.to_string();
                                                        if !this.source_text_cache.trim().is_empty() {
                                                            this.trigger_translate_now(cx);
                                                        } else {
                                                            cx.notify();
                                                        }
                                                    }))
                                                    .child(i18n::t_or(
                                                        "",
                                                        pre.label_zh,
                                                        pre.label_en,
                                                    ))
                                            })),
                                    ),
                                )
                            }),
                    )
                    // 右侧：剪贴板自动监听 + 窗口置顶 + 历史/生词抽屉切换
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .items_center()
                            .gap(px(5.0))
                            .child(titlebar_clickable(
                                h_dir()
                                    .id("tr-win-clip-watch")
                                    .h(px(24.0))
                                    .px(px(8.0))
                                    .rounded(px(99.0))
                                    .gap(px(5.0))
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(if watch_on {
                                        pal.accent_soft
                                    } else {
                                        pal.control_track
                                    })
                                    .border_1()
                                    .border_color(if watch_on {
                                        pal.accent
                                    } else {
                                        pal.border_hairline
                                    })
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .tooltip(move |w, cx| Tooltip::new(watch_tip.clone()).build(w, cx))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_clipboard_watch(cx);
                                    }))
                                    .when(watch_on, |el| {
                                        el.child(
                                            div()
                                                .size(px(6.0))
                                                .rounded(px(99.0))
                                                .bg(pal.accent),
                                        )
                                    })
                                    .child(lucide_svg("clipboard-list", 12.5).text_color(
                                        if watch_on {
                                            pal.accent_text
                                        } else {
                                            pal.text_secondary
                                        },
                                    ))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(TYPE_CAPTION))
                                            .font_weight(if watch_on {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .text_color(if watch_on {
                                                pal.accent_text
                                            } else {
                                                pal.text_secondary
                                            })
                                            .child(i18n::t_or("", "监听", "Watch")),
                                    ),
                            ))
                            .child(titlebar_clickable(
                                div()
                                    .id("tr-win-topmost")
                                    .size(px(24.0))
                                    .rounded(px(R_CONTROL))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .bg(if pin_on {
                                        pal.accent_soft
                                    } else {
                                        gpui_kit::transparent_black()
                                    })
                                    .border_1()
                                    .border_color(if pin_on {
                                        pal.accent
                                    } else {
                                        gpui_kit::transparent_black()
                                    })
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .tooltip(move |w, cx| Tooltip::new(pin_tip.clone()).build(w, cx))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_topmost(cx);
                                    }))
                                    .child(lucide_svg("pin", 13.0).text_color(if pin_on {
                                        pal.accent_text
                                    } else {
                                        pal.text_secondary
                                    })),
                            ))
                            .child(titlebar_clickable(
                                h_dir()
                                    .id("tr-win-drawer-toggle")
                                    .h(px(24.0))
                                    .px(px(7.0))
                                    .rounded(px(R_CONTROL))
                                    .gap(px(4.5))
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(if drawer_on {
                                        pal.accent_soft
                                    } else {
                                        gpui_kit::transparent_black()
                                    })
                                    .border_1()
                                    .border_color(if drawer_on {
                                        pal.accent
                                    } else {
                                        gpui_kit::transparent_black()
                                    })
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .tooltip(move |w, cx| {
                                        Tooltip::new(drawer_tip.clone()).build(w, cx)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.drawer_open = !this.drawer_open;
                                        if this.drawer_open {
                                            this.refresh_history_and_vocab();
                                        }
                                        cx.notify();
                                    }))
                                    .child(
                                        lucide_svg(
                                            if drawer_on {
                                                "panel-left-close"
                                            } else {
                                                "history"
                                            },
                                            13.0,
                                        )
                                        .text_color(if drawer_on {
                                            pal.accent_text
                                        } else {
                                            pal.text_secondary
                                        }),
                                    )
                                    .when(vocab_count > 0, |el| {
                                        el.child(
                                            div()
                                                .px(px(4.5))
                                                .rounded(px(99.0))
                                                .bg(if drawer_on {
                                                    pal.accent
                                                } else {
                                                    pal.control_track
                                                })
                                                .text_size(crate::typography::fpx(TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .tabular_nums()
                                                .text_color(if drawer_on {
                                                    Hsla::from(rgb(0xFFFFFF))
                                                } else {
                                                    pal.text_secondary
                                                })
                                                .child(vocab_count.to_string()),
                                        )
                                    }),
                            )),
                    ),
            )
    }

    pub(super) fn render_lang_and_engine_bar(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let src_label = if self.source_lang == "auto" && !self.detected_source_lang.is_empty() {
            format!(
                "{} · {}",
                i18n::t_or_str("", "自动检测", "Auto"),
                lang_display_name(&self.detected_source_lang)
            )
        } else {
            lang_display_name(&self.source_lang)
        };
        let tgt_label = format_target_button_label(&self.source_lang, &self.target_lang, &self.effective_target_lang);
        let swap_tip = i18n::t_or("", "互换源语种与目标语种", "Swap source and target languages");
        let src_open = self.lang_dropdown == Some(LangDropdownTarget::Source);
        let tgt_open = self.lang_dropdown == Some(LangDropdownTarget::Target);

        v_flex()
            .w_full()
            .gap(px(8.0))
            // 1. 语言对选择器行
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .gap(px(8.0))
                    // 源语种按钮
                    .child(
                        h_dir()
                            .id("tr-lang-src-btn")
                            .flex_1()
                            .min_w_0()
                            .h(crate::typography::spx(BTN_H_STANDARD))
                            .px(crate::typography::spx(10.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(if src_open {
                                pal.accent
                            } else {
                                pal.border_subtle
                            })
                            .hover(|s| s.bg(pal.wash))
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_lang_dropdown(LangDropdownTarget::Source, cx);
                            }))
                            .child(
                                h_dir()
                                    .min_w_0()
                                    .flex_1()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(lucide_svg("globe", 13.5).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(crate::typography::fpx(TYPE_BODY))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_primary)
                                            .child(src_label),
                                    ),
                            )
                            .child(
                                lucide_svg(
                                    if src_open { "chevron-up" } else { "chevron-down" },
                                    13.0,
                                )
                                .text_color(pal.text_muted),
                            ),
                    )
                    // 互换按钮
                    .child(
                        div()
                            .id("tr-lang-swap-btn")
                            .size(crate::typography::spx(BTN_H_STANDARD))
                            .flex_shrink_0()
                            .rounded(px(99.0))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .hover(|s| s.bg(pal.accent_soft).border_color(pal.accent))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .tooltip(move |w, cx| Tooltip::new(swap_tip.clone()).build(w, cx))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.swap_languages(cx);
                            }))
                            .child(lucide_svg("repeat", 14.0).text_color(pal.text_secondary)),
                    )
                    // 目标语种按钮
                    .child(
                        h_dir()
                            .id("tr-lang-tgt-btn")
                            .flex_1()
                            .min_w_0()
                            .h(crate::typography::spx(BTN_H_STANDARD))
                            .px(crate::typography::spx(10.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(if tgt_open {
                                pal.accent
                            } else {
                                pal.border_subtle
                            })
                            .hover(|s| s.bg(pal.wash))
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_lang_dropdown(LangDropdownTarget::Target, cx);
                            }))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .text_size(crate::typography::fpx(TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(tgt_label),
                            )
                            .child(
                                lucide_svg(
                                    if tgt_open { "chevron-up" } else { "chevron-down" },
                                    13.0,
                                )
                                .text_color(pal.text_muted),
                            ),
                    ),
            )
            // 2. 多引擎并行勾选芯片条（1..=4 家）
            .child(
                h_dir()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .gap(px(5.0))
                    .child(
                        div()
                            .text_size(crate::typography::fpx(TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(i18n::t_or("", "并行引擎：", "Engines:")),
                    )
                    .children({
                        let chips: Vec<(String, String)> = if !self.configured_profiles.is_empty() {
                            self.configured_profiles.clone()
                        } else {
                            COMPARE_ENGINES
                                .iter()
                                .map(|eng| {
                                    (
                                        eng.id.to_string(),
                                        i18n::t_or_str("", eng.label_zh, eng.label_en),
                                    )
                                })
                                .collect()
                        };
                        chips.into_iter().map(|(eid, label)| {
                            let checked = self.selected_engines.iter().any(|s| s == &eid);
                            let eid_click = eid.clone();
                            h_dir()
                                .id(SharedString::from(format!("tr-eng-chip-{eid}")))
                                .h(px(24.0))
                                .px(px(8.0))
                                .rounded(px(99.0))
                                .gap(px(4.0))
                                .items_center()
                                .cursor_pointer()
                                .bg(if checked {
                                    pal.accent_soft
                                } else {
                                    pal.surface_bg
                                })
                                .border_1()
                                .border_color(if checked {
                                    pal.accent
                                } else {
                                    pal.border_hairline
                                })
                                .hover(|s| s.bg(pal.wash_strong))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_engine_chip(&eid_click, cx);
                                }))
                                .when(checked, |chip| {
                                    chip.child(lucide_svg("check", 11.5).text_color(pal.accent_text))
                                })
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(TYPE_CAPTION))
                                        .font_weight(if checked {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .text_color(if checked {
                                            pal.accent_text
                                        } else {
                                            pal.text_secondary
                                        })
                                        .child(label),
                                )
                        })
                    })
                    .child(
                        div()
                            .px(px(5.0))
                            .text_size(crate::typography::fpx(TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .tabular_nums()
                            .text_color(pal.text_muted)
                            .child(ltr_isolate(&format!(
                                "{}/{MAX_COMPARE_ENGINES}",
                                self.selected_engines.len()
                            ))),
                    ),
            )
    }

    pub(super) fn toggle_lang_dropdown(&mut self, target: LangDropdownTarget, cx: &mut Context<Self>) {
        if self.lang_dropdown == Some(target) {
            self.lang_dropdown = None;
            cx.notify();
            return;
        }
        self.lang_dropdown = Some(target);
        let is_src = target == LangDropdownTarget::Source;
        let current = if is_src { self.source_lang.as_str() } else { self.target_lang.as_str() };
        let options: Vec<&LangOptionSpec> = SOURCE_LANG_OPTIONS
            .iter()
            .filter(|opt| is_src || opt.code != "auto")
            .collect();
        let current_canon = canonical_lang_key(current);
        let selected_idx = options.iter().position(|opt| current_canon == opt.code).unwrap_or(0);
        let (_, body_h, _, _) = compute_lang_dropdown_heights(options.len());
        let off_y = crate::floating_dropdown::compute_dropdown_scroll_offset(
            selected_idx,
            options.len(),
            29.0,
            2.0,
            10.0,
            body_h,
        );
        self.lang_dropdown_scroll_handle.set_offset(point(px(0.0), px(off_y)));
        cx.notify();
    }

    pub(super) fn render_lang_dropdown_popover(
        &self,
        target: LangDropdownTarget,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_src = target == LangDropdownTarget::Source;
        let current = if is_src {
            self.source_lang.as_str()
        } else {
            self.target_lang.as_str()
        };
        let options: Vec<&LangOptionSpec> = SOURCE_LANG_OPTIONS
            .iter()
            .filter(|opt| is_src || opt.code != "auto")
            .collect();
        let rtl = is_rtl();
        let align_right = compute_lang_dropdown_align_right(target, rtl);
        let (panel_h, body_h, _, scrollable) = compute_lang_dropdown_heights(options.len());
        let current_canon = canonical_lang_key(current);
        let items: Vec<AnyElement> = options
            .into_iter()
            .map(|opt| {
                let selected = current_canon == opt.code;
                let code = opt.code;
                h_dir()
                    .id(SharedString::from(format!("tr-lang-opt-{code}")))
                    .w_full()
                    .flex_shrink_0()
                    .h(px(29.0))
                    .px(px(9.0))
                    .rounded(px(R_CONTROL))
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .bg(if selected { pal.accent_soft } else { gpui_kit::transparent_black() })
                    .hover(|s| s.bg(pal.wash_strong))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if is_src { this.source_lang = code.to_string(); } else { this.target_lang = code.to_string(); }
                        this.effective_target_lang.clear();
                        this.lang_dropdown = None;
                        if !this.source_text_cache.trim().is_empty() { this.trigger_translate_now(cx); } else { cx.notify(); }
                    }))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_size(crate::typography::fpx(TYPE_BODY))
                            .font_weight(if selected {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if selected {
                                pal.accent_text
                            } else {
                                pal.text_primary
                            })
                            .child(i18n::t_or("", opt.label_zh, opt.label_en)),
                    )
                    .when(selected, |row| {
                        row.child(lucide_svg("check", 13.0).flex_shrink_0().text_color(pal.accent_text))
                    })
                    .into_any_element()
            })
            .collect();

        div()
            .id("tr-lang-dropdown-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.lang_dropdown = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.lang_dropdown = None;
                    cx.notify();
                }),
            )
            .child(
                opaque_popover_shell("tr-lang-dropdown-panel", pal)
                    .top(px(46.0))
                    .when(!align_right, |el| el.left(px(14.0)))
                    .when(align_right, |el| el.right(px(14.0)))
                    .w(px(236.0))
                    .h(px(panel_h))
                    .child(crate::floating_dropdown::render_floating_menu_scroll_body(
                        "tr-lang-dropdown-scroll",
                        "tr-lang-dropdown-sb",
                        &self.lang_dropdown_scroll_handle,
                        body_h,
                        scrollable,
                        5.0,
                        5.0,
                        2.0,
                        rtl,
                        items,
                    )),
            )
    }


    pub(super) fn render_drawer_panel(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let is_history = self.drawer_tab == DrawerTab::History;
        let vocab_cnt = self.vocab_items.len();
        let vocab_label = i18n::tr_zh_fmt_str(
            "生词本 ({{count}})",
            &[("count", &vocab_cnt.to_string())],
        );
        let filtered_history =
            filter_history_entries(&self.history_items, &self.drawer_filter_query);
        let filtered_vocab = filter_vocab_entries(&self.vocab_items, &self.drawer_filter_query);
        let mono = cached_mono_font_family();

        v_flex()
            .w(px(264.0))
            .flex_shrink_0()
            .h_full()
            .bg(pal.surface_elevated)
            .border_start_1()
            .border_color(pal.divider)
            .p(px(10.0))
            .gap(px(9.0))
            // 顶部两段切换：翻译历史 / 生词本 (N)
            .child(
                segmented_track(pal)
                    .w_full()
                    .child(
                        segmented_item(
                            "tr-drawer-tab-history",
                            i18n::t_or_str("", "翻译历史", "History"),
                            is_history,
                            26.0,
                            pal,
                        )
                        .flex_1()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.drawer_tab = DrawerTab::History;
                            cx.notify();
                        })),
                    )
                    .child(
                        segmented_item(
                            "tr-drawer-tab-vocab",
                            vocab_label,
                            !is_history,
                            26.0,
                            pal,
                        )
                        .flex_1()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.drawer_tab = DrawerTab::Vocab;
                            cx.notify();
                        })),
                    ),
            )
            // 轻量筛选输入
            .child(
                div()
                    .w_full()
                    .child(t3k_input(&self.drawer_filter_input, BTN_H_STANDARD).cleanable(true)),
            )
            // 列表主体
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scrollbar()
                    .gap(px(6.0))
                    .when(is_history, |list| {
                        if filtered_history.is_empty() {
                            list.child(
                                div()
                                    .py(px(24.0))
                                    .px(px(10.0))
                                    .text_size(crate::typography::fpx(TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or(
                                        "",
                                        "暂无翻译历史记录",
                                        "No translation history yet",
                                    )),
                            )
                        } else {
                            list.children(filtered_history.into_iter().enumerate().map(|(i, h)| {
                                let src = h.source_text.clone();
                                let tr = h.translated_text.clone();
                                let src_lang = h.source_lang.clone();
                                let tgt_lang = h.target_lang.clone();
                                let prov = h.provider_id.clone();
                                let ts = h.timestamp.clone();
                                v_flex()
                                    .id(SharedString::from(format!("tr-hist-item-{i}")))
                                    .w_full()
                                    .p(px(9.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_bg)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .hover(|s| s.bg(pal.wash).border_color(pal.accent_border))
                                    .cursor_pointer()
                                    .gap(px(3.5))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if !src_lang.is_empty() {
                                            this.source_lang = src_lang.clone();
                                        }
                                        if !tgt_lang.is_empty() && tgt_lang != "auto" {
                                            this.target_lang = tgt_lang.clone();
                                        }
                                        this.apply_external_text(src.clone(), false, window, cx);
                                        if !tr.trim().is_empty() {
                                            this.engine_results = vec![EngineTranslationItem {
                                                provider_id: prov.clone(),
                                                display_name: engine_display_name(&prov, &prov),
                                                success: true,
                                                text: tr.clone(),
                                                elapsed_ms: 0,
                                                error: String::new(),
                                            }];
                                            cx.notify();
                                        } else {
                                            this.trigger_translate_now(cx);
                                        }
                                    }))
                                    .child(
                                        div()
                                            .w_full()
                                            .truncate()
                                            .text_size(crate::typography::fpx(TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(h.source_text.clone()),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .truncate()
                                            .text_size(crate::typography::fpx(TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(h.translated_text.clone()),
                                    )
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(engine_display_name(
                                                        &h.provider_id,
                                                        &h.provider_id,
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .tabular_nums()
                                                    .text_color(pal.text_muted)
                                                    .child(ts),
                                            ),
                                    )
                            }))
                        }
                    })
                    .when(!is_history, |list| {
                        if filtered_vocab.is_empty() {
                            list.child(
                                div()
                                    .py(px(24.0))
                                    .px(px(10.0))
                                    .text_size(crate::typography::fpx(TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or(
                                        "",
                                        "生词本暂无收藏，在词典卡或译文卡点击星标即可收藏",
                                        "No saved words yet. Click the star on any dictionary or result card.",
                                    )),
                            )
                        } else {
                            list.children(filtered_vocab.into_iter().enumerate().map(|(i, v)| {
                                let word_click = v.word.clone();
                                let word_del = v.word.clone();
                                let trans_del = v.translation.clone();
                                let del_tip = i18n::t_or("", "移出生词本", "Remove word");
                                v_flex()
                                    .id(SharedString::from(format!("tr-vocab-item-{i}")))
                                    .w_full()
                                    .p(px(9.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_bg)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .hover(|s| s.bg(pal.wash).border_color(pal.accent_border))
                                    .cursor_pointer()
                                    .gap(px(3.0))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.apply_external_text(
                                            word_click.clone(),
                                            true,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(4.0))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .flex_1()
                                                    .truncate()
                                                    .text_size(crate::typography::fpx(TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(v.word.clone()),
                                            )
                                            .child(
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "tr-vocab-del-{i}"
                                                    )))
                                                    .size(px(22.0))
                                                    .flex_shrink_0()
                                                    .rounded(px(R_CHIP))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(pal.wash_strong))
                                                    .tooltip(move |w, cx| {
                                                        Tooltip::new(del_tip.clone()).build(w, cx)
                                                    })
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        |_, _, cx| cx.stop_propagation(),
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.toggle_vocab_entry(
                                                            word_del.clone(),
                                                            String::new(),
                                                            trans_del.clone(),
                                                            String::new(),
                                                            cx,
                                                        );
                                                    }))
                                                    .child(
                                                        lucide_svg("trash-2", 12.0)
                                                            .text_color(pal.text_muted),
                                                    ),
                                            ),
                                    )
                                    .when(!v.phonetic.is_empty(), |card| {
                                        card.child(
                                            div()
                                                .font_family(mono.clone())
                                                .text_size(crate::typography::fpx(TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.accent_text)
                                                .child(ltr_isolate(&v.phonetic)),
                                        )
                                    })
                                    .child(
                                        div()
                                            .w_full()
                                            .whitespace_normal()
                                            .text_size(crate::typography::fpx(TYPE_CAPTION))
                                            .line_height(crate::typography::spx(LH_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(v.translation.clone()),
                                    )
                            }))
                        }
                    }),
            )
            // 底部操作条（清空历史 / 导出 CSV & Anki）
            .child(flat_divider(pal))
            .child(if is_history {
                t3k_button(
                    "tr-drawer-clear-hist",
                    i18n::t_or("", "清空历史", "Clear History"),
                    BTN_H_STANDARD,
                )
                .outline()
                .w_full()
                .rounded(px(R_CONTROL))
                .icon(t3k_btn_icon("trash-2"))
                .disabled(self.history_items.is_empty())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.clear_history(cx);
                }))
                .into_any_element()
            } else {
                h_dir()
                    .w_full()
                    .gap(px(6.0))
                    .child(
                        t3k_button(
                            "tr-vocab-exp-csv",
                            i18n::t_or("", "导出 CSV", "CSV"),
                            BTN_H_STANDARD,
                        )
                        .outline()
                        .flex_1()
                        .rounded(px(R_CONTROL))
                        .icon(t3k_btn_icon("download"))
                        .disabled(self.vocab_items.is_empty())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.export_vocab("csv", cx);
                        })),
                    )
                    .child(
                        t3k_button(
                            "tr-vocab-exp-anki",
                            i18n::t_or("", "导出 Anki", "Anki"),
                            BTN_H_STANDARD,
                        )
                        .primary()
                        .flex_1()
                        .rounded(px(R_CONTROL))
                        .icon(t3k_btn_icon("download"))
                        .disabled(self.vocab_items.is_empty())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.export_vocab("anki", cx);
                        })),
                    )
                    .into_any_element()
            })
    }

    pub(super) fn render_toast_overlay(&self, pal: GpuiPalette) -> Option<Div> {
        let (msg, is_err, _) = self.toast.as_ref()?;
        Some(
            div()
                .absolute()
                .bottom(px(14.0))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    h_dir()
                        .max_w(px(460.0))
                        .px(px(12.0))
                        .py(px(7.0))
                        .rounded(px(R_OVERLAY))
                        .bg(pal.popover_bg)
                        .border_1()
                        .border_color(if *is_err {
                            pal.danger
                        } else {
                            pal.overlay_border
                        })
                        .shadow(floating_shadows(pal.dark))
                        .occlude()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            lucide_svg(if *is_err { "circle-alert" } else { "check" }, 13.5)
                                .text_color(if *is_err { pal.danger } else { pal.success }),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .whitespace_normal()
                                .text_size(crate::typography::fpx(TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_primary)
                                .child(msg.clone()),
                        ),
                ),
        )
    }
}

impl Render for TranslatorAppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::theme_bridge::sync_window_rem_size(window);
        let _ = self.drain_async_messages(cx);
        let cur_locale = i18n::locale_code();
        if cur_locale != self.last_locale_code {
            self.last_locale_code = cur_locale;
            let ph = i18n::t_or(
                "",
                "输入或粘贴任意文本，Ctrl+Enter 立即翻译；输入单个英文词自动查词典...",
                "Type or paste text (Ctrl+Enter to translate; single English word opens dictionary)...",
            );
            self.source_input.update(cx, |st, cx| {
                st.set_placeholder(ph, window, cx);
            });
            let fph = i18n::t_or("", "筛选历史或生词...", "Filter history or vocab...");
            self.drawer_filter_input.update(cx, |st, cx| {
                st.set_placeholder(fph, window, cx);
            });
        }

        let pal = crate::window_shell::palette_for_main_window(self.dark, &self.accent, window);
        let vp_w = window.viewport_size().width;
        let compact_titlebar = vp_w < px(580.0);

        v_flex()
            .id("translator-window-root")
            .track_focus(&self.focus_handle)
            .relative()
            .size_full()
            .bg(pal.window_bg)
            .text_color(pal.text_primary)
            .overflow_hidden()
            // 1. 自定义无边框玻璃标题栏
            .child(self.render_titlebar(pal, vp_w, compact_titlebar, cx))
            // 2. 主体容器（左侧翻译工作区 + 右侧可展开历史/生词抽屉；RTL 自动镜像）
            .child(
                h_dir()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .child(
                        v_flex()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .px(px(14.0))
                            .pt(px(10.0))
                            .pb(px(10.0))
                            .gap(px(10.0))
                            .overflow_hidden()
                            .child(self.render_lang_and_engine_bar(pal, cx))
                            .child(self.render_source_input_card(pal, cx))
                            .child(self.render_results_area(pal, cx))
                            .when_some(self.lang_dropdown, |host, target| {
                                host.child(self.render_lang_dropdown_popover(target, pal, cx))
                            }),
                    )
                    .when(self.drawer_open, |row| {
                        row.child(self.render_drawer_panel(pal, cx))
                    }),
            )
            // 3. 轻量底部 Toast 浮条
            .when_some(self.render_toast_overlay(pal), |root, toast| {
                root.child(toast)
            })
    }
}

