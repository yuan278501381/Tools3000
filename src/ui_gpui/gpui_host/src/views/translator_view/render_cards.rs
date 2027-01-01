use super::*;

impl TranslatorAppView {
    pub(super) fn render_source_input_card(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let char_count = self.source_text_cache.chars().count();
        let has_text = !self.source_text_cache.trim().is_empty();
        let speaking_src = self.speaking_tag.as_deref() == Some("source");
        let speak_tip = if speaking_src {
            i18n::t_or("", "停止朗读", "Stop reading")
        } else {
            i18n::t_or("", "朗读原文", "Read source text")
        };
        let paste_tip = i18n::t_or("", "从剪贴板粘贴并翻译", "Paste from clipboard & translate");
        let clear_tip = i18n::t_or("", "清空原文与译文", "Clear input & results");

        elevated_card(pal)
            .w_full()
            .p(px(12.0))
            .gap(px(8.0))
            .child(div().w_full().min_w_0().child(t3k_textarea(&self.source_input)))
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .flex_wrap()
                    // 左侧：字符计数 + 原文轻操作钮
                    .child(
                        h_dir()
                            .items_center()
                            .gap(px(5.0))
                            .child(
                                div()
                                    .px(px(6.5))
                                    .py(px(2.0))
                                    .rounded(px(R_CHIP))
                                    .bg(pal.control_track)
                                    .text_size(crate::typography::fpx(TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .tabular_nums()
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_fmt_str(
                                        "{{count}} 字",
                                        &[("count", &char_count.to_string())],
                                    )),
                            )
                            .when(has_text, |row| {
                                row.child(
                                    div()
                                        .id("tr-src-speak")
                                        .size(px(26.0))
                                        .rounded(px(R_CONTROL))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .bg(if speaking_src {
                                            pal.accent_soft
                                        } else {
                                            gpui_kit::transparent_black()
                                        })
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .tooltip(move |w, cx| {
                                            Tooltip::new(speak_tip.clone()).build(w, cx)
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let txt = this.source_text_cache.clone();
                                            let lang_code = if this.source_lang == "auto" {
                                                this.detected_source_lang.as_str()
                                            } else {
                                                this.source_lang.as_str()
                                            };
                                            let tts = tts_lang_for_code(lang_code);
                                            this.toggle_speak_tts("source", &txt, tts, cx);
                                        }))
                                        .child(
                                            lucide_svg(
                                                if speaking_src { "volume-x" } else { "volume-2" },
                                                13.5,
                                            )
                                            .text_color(if speaking_src {
                                                pal.accent_text
                                            } else {
                                                pal.text_secondary
                                            }),
                                        ),
                                )
                            })
                            .when(has_text, |row| {
                                row.child(crate::views::translator_zh_convert::render_zh_convert_button(
                                    pal,
                                    cx.listener(|this, _, _, _cx| {
                                        let text = this.source_text_cache.trim().to_string();
                                        if text.is_empty() || !is_ipc_connected() { return; }
                                        let tx = this.async_tx.clone();
                                        call_rpc("translator", "translate.convertChineseScript",
                                            serde_json::json!({ "text": text, "direction": "auto" }),
                                            move |resp| { let _ = tx.send(TranslatorAsyncMsg::ZhConvertDone(resp)); });
                                    }),
                                ))
                            })
                            .child(
                                div()
                                    .id("tr-src-paste")
                                    .h(px(26.0))
                                    .px(px(7.0))
                                    .rounded(px(R_CONTROL))
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .tooltip(move |w, cx| Tooltip::new(paste_tip.clone()).build(w, cx))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if let Some(txt) =
                                            cx.read_from_clipboard().and_then(|c| c.text())
                                            && !txt.trim().is_empty() {
                                                this.apply_external_text(txt, true, window, cx);
                                                return;
                                            }
                                        this.show_toast(
                                            i18n::t_or_str(
                                                "",
                                                "剪贴板中没有可粘贴的纯文本",
                                                "No plain text found in clipboard",
                                            ),
                                            true,
                                            cx,
                                        );
                                    }))
                                    .child(
                                        lucide_svg("clipboard-list", 13.0)
                                            .text_color(pal.text_secondary),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::t_or("", "粘贴", "Paste")),
                                    ),
                            )
                            .when(has_text, |row| {
                                row.child(
                                    div()
                                        .id("tr-src-clear")
                                        .size(px(26.0))
                                        .rounded(px(R_CONTROL))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .tooltip(move |w, cx| {
                                            Tooltip::new(clear_tip.clone()).build(w, cx)
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.source_text_cache.clear();
                                            this.source_input.update(cx, |st, cx| {
                                                st.set_value("", window, cx);
                                            });
                                            this.translate_seq = this.translate_seq.wrapping_add(1);
                                            this.translating = false;
                                            this.dict_loading = false;
                                            this.engine_results.clear();
                                            this.dict_result = None;
                                            this.detected_source_lang.clear();
                                            this.effective_target_lang.clear();
                                            cx.notify();
                                        }))
                                        .child(
                                            lucide_svg("trash-2", 13.0)
                                                .text_color(pal.text_secondary),
                                        ),
                                )
                            }),
                    )
                    // 右侧：快捷键微标 + 主题色「翻译」主按钮
                    .child(
                        h_dir()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(ltr_isolate("Ctrl+Enter")),
                            )
                            .child(
                                t3k_button(
                                    "tr-run-now",
                                    if self.translating {
                                        i18n::t_or("", "翻译中...", "Translating...")
                                    } else {
                                        i18n::t_or("", "翻译", "Translate")
                                    },
                                    BTN_H_COMPACT + 2.0,
                                )
                                .primary()
                                .px(crate::typography::spx(12.0))
                                .rounded(px(R_CONTROL))
                                .icon(t3k_btn_icon("sparkles"))
                                .disabled(!has_text)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.trigger_translate_now(cx);
                                })),
                            ),
                    ),
            )
    }

    pub(super) fn render_dictionary_card(
        &self,
        dict: &DictLookupData,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let saved = is_word_saved_in_vocab(&self.vocab_items, &dict.word);
        let gold = Hsla::from(rgb(0xF59E0B));
        let gold_soft = hex_alpha(0xF59E0B, if pal.dark { 0x28 } else { 0x18 });
        let gold_border = hex_alpha(0xF59E0B, if pal.dark { 0x62 } else { 0x4A });
        let mono = cached_mono_font_family();

        let word_for_vocab = dict.word.clone();
        let phonetic_for_vocab = dict.primary_phonetic();
        let trans_for_vocab = dict.summary_translation();
        let word_for_us = dict.word.clone();
        let word_for_uk = dict.word.clone();
        let speaking_us = self.speaking_tag.as_deref() == Some("dict:us");
        let speaking_uk = self.speaking_tag.as_deref() == Some("dict:uk");

        elevated_card(pal)
            .w_full()
            .p(px(14.0))
            .gap(px(10.0))
            .border_color(hex_alpha(pal.accent_hex, if pal.dark { 0x44 } else { 0x2E }))
            // 词头 + 来源微标 + 生词本暖金星标钮
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .flex_wrap()
                    .child(
                        h_dir()
                            .items_center()
                            .gap(px(8.0))
                            .flex_wrap()
                            .child(lucide_svg("book-open", 16.0).text_color(pal.accent_text))
                            .child(
                                div()
                                    .font_family(mono.clone())
                                    .text_size(crate::typography::fpx(TYPE_DISPLAY))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(pal.text_primary)
                                    .child(ltr_isolate(&dict.word)),
                            )
                            .when(!dict.source.is_empty(), |r| {
                                r.child(
                                    div()
                                        .px(px(6.5))
                                        .py(px(1.5))
                                        .rounded(px(R_CHIP))
                                        .bg(pal.control_track)
                                        .text_size(crate::typography::fpx(TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(dict.source.clone()),
                                )
                            }),
                    )
                    .child(
                        h_dir()
                            .id("tr-dict-vocab-toggle")
                            .h(px(26.0))
                            .px(px(9.0))
                            .rounded(px(99.0))
                            .gap(px(5.0))
                            .items_center()
                            .cursor_pointer()
                            .bg(if saved { gold_soft } else { pal.control_track })
                            .border_1()
                            .border_color(if saved {
                                gold_border
                            } else {
                                pal.border_hairline
                            })
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_vocab_entry(
                                    word_for_vocab.clone(),
                                    phonetic_for_vocab.clone(),
                                    trans_for_vocab.clone(),
                                    String::new(),
                                    cx,
                                );
                            }))
                            .child(lucide_svg("star", 13.0).text_color(if saved {
                                gold
                            } else {
                                pal.text_secondary
                            }))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if saved { gold } else { pal.text_secondary })
                                    .child(if saved {
                                        i18n::t_or("", "已收藏", "Saved")
                                    } else {
                                        i18n::t_or("", "加入生词本", "Save Word")
                                    }),
                            ),
                    ),
            )
            // 美式 / 英式音标胶囊 + 朗读按钮
            .when(!dict.phonetic_us.is_empty() || !dict.phonetic_uk.is_empty(), |card| {
                card.child(
                    h_dir()
                        .w_full()
                        .flex_wrap()
                        .gap(px(8.0))
                        .items_center()
                        .when(!dict.phonetic_us.is_empty(), |row| {
                            row.child(
                                h_dir()
                                    .id("tr-dict-speak-us")
                                    .h(px(24.0))
                                    .px(px(8.0))
                                    .rounded(px(99.0))
                                    .gap(px(5.0))
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(if speaking_us {
                                        pal.accent_soft
                                    } else {
                                        pal.surface_elevated
                                    })
                                    .border_1()
                                    .border_color(if speaking_us {
                                        pal.accent
                                    } else {
                                        pal.border_hairline
                                    })
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_speak_tts("dict:us", &word_for_us, "en-US", cx);
                                    }))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.accent_text)
                                            .child(i18n::t_or("", "美", "US")),
                                    )
                                    .child(
                                        div()
                                            .font_family(mono.clone())
                                            .text_size(crate::typography::fpx(TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(ltr_isolate(&dict.phonetic_us)),
                                    )
                                    .child(
                                        lucide_svg(
                                            if speaking_us { "volume-x" } else { "volume-2" },
                                            12.0,
                                        )
                                        .text_color(pal.accent_text),
                                    ),
                            )
                        })
                        .when(!dict.phonetic_uk.is_empty(), |row| {
                            row.child(
                                h_dir()
                                    .id("tr-dict-speak-uk")
                                    .h(px(24.0))
                                    .px(px(8.0))
                                    .rounded(px(99.0))
                                    .gap(px(5.0))
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(if speaking_uk {
                                        pal.accent_soft
                                    } else {
                                        pal.surface_elevated
                                    })
                                    .border_1()
                                    .border_color(if speaking_uk {
                                        pal.accent
                                    } else {
                                        pal.border_hairline
                                    })
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_speak_tts("dict:uk", &word_for_uk, "en-GB", cx);
                                    }))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.accent_text)
                                            .child(i18n::t_or("", "英", "UK")),
                                    )
                                    .child(
                                        div()
                                            .font_family(mono.clone())
                                            .text_size(crate::typography::fpx(TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(ltr_isolate(&dict.phonetic_uk)),
                                    )
                                    .child(
                                        lucide_svg(
                                            if speaking_uk { "volume-x" } else { "volume-2" },
                                            12.0,
                                        )
                                        .text_color(pal.accent_text),
                                    ),
                            )
                        }),
                )
            })
            .child(flat_divider(pal))
            // 词性分组释义与例句
            .child(
                v_flex()
                    .w_full()
                    .gap(px(8.0))
                    .children(dict.meanings.iter().map(|m| {
                        v_flex()
                            .w_full()
                            .gap(px(4.0))
                            .child(
                                h_dir()
                                    .w_full()
                                    .items_start()
                                    .gap(px(8.0))
                                    .when(!m.pos.is_empty(), |r| {
                                        r.child(
                                            div()
                                                .flex_shrink_0()
                                                .px(px(6.0))
                                                .py(px(1.5))
                                                .rounded(px(R_CHIP))
                                                .bg(pal.accent_soft)
                                                .font_family(mono.clone())
                                                .text_size(crate::typography::fpx(TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.accent_text)
                                                .child(ltr_isolate(&m.pos)),
                                        )
                                    })
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(3.0))
                                            .children(m.definitions.iter().map(|def| {
                                                div()
                                                    .w_full()
                                                    .whitespace_normal()
                                                    .text_start_dir()
                                                    .text_size(crate::typography::fpx(TYPE_BODY))
                                                    .line_height(crate::typography::spx(20.0))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_primary)
                                                    .child(def.clone())
                                            })),
                                    ),
                            )
                            .when(!m.examples.is_empty(), |col| {
                                col.child(
                                    v_flex()
                                        .w_full()
                                        .pl(px(10.0))
                                        .py(px(4.0))
                                        .border_start_1()
                                        .border_color(pal.border_subtle)
                                        .gap(px(2.5))
                                        .children(m.examples.iter().take(3).map(|ex| {
                                            div()
                                                .w_full()
                                                .whitespace_normal()
                                                .italic()
                                                .text_size(crate::typography::fpx(TYPE_CAPTION))
                                                .line_height(crate::typography::spx(LH_CAPTION + 1.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(ex.clone())
                                        })),
                                )
                            })
                    })),
            )
            // 词态变化芯片
            .when(!dict.forms.is_empty(), |card| {
                card.child(
                    h_dir()
                        .w_full()
                        .flex_wrap()
                        .gap(px(5.0))
                        .pt(px(2.0))
                        .children(dict.forms.iter().map(|f| {
                            div()
                                .px(px(7.0))
                                .py(px(2.0))
                                .rounded(px(R_CHIP))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .text_size(crate::typography::fpx(TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_secondary)
                                .child(f.clone())
                        })),
                )
            })
    }

    pub(super) fn render_engine_result_card(
        &self,
        idx: usize,
        item: &EngineTranslationItem,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let disp_name = engine_display_name(&item.provider_id, &item.display_name);
        let copy_tag = format!("eng-copy:{}", item.provider_id);
        let speak_tag = format!("eng-speak:{}", item.provider_id);
        let just_copied = self
            .copied_tag
            .as_ref()
            .is_some_and(|(t, _)| t == &copy_tag);
        let speaking = self.speaking_tag.as_deref() == Some(speak_tag.as_str());
        let saved_vocab = is_word_saved_in_vocab(&self.vocab_items, &self.source_text_cache);
        let gold = Hsla::from(rgb(0xF59E0B));

        let text_for_copy = item.text.clone();
        let text_for_speak = item.text.clone();
        let text_for_vocab = item.text.clone();
        let copy_tag_click = copy_tag.clone();
        let speak_tag_click = speak_tag.clone();
        let eff_lang = if !self.effective_target_lang.is_empty() {
            self.effective_target_lang.clone()
        } else {
            self.target_lang.clone()
        };
        let reverse_badge = item.success.then(|| {
            resolve_reverse_target_badge_lang(&self.source_lang, &self.target_lang, &self.effective_target_lang)
        }).flatten();
        let reverse_tip = i18n::t_or("", "已自动反向互译为第二语言", "Auto-reversed to secondary target language");
        let needs_key = engine_needs_key(&item.provider_id);

        let copy_tip = i18n::t_or("", "复制译文", "Copy translation");
        let speak_tip = if speaking {
            i18n::t_or("", "停止朗读", "Stop reading")
        } else {
            i18n::t_or("", "朗读译文", "Read translation")
        };
        let vocab_tip = if saved_vocab {
            i18n::t_or("", "移出生词本", "Remove from vocab book")
        } else {
            i18n::t_or("", "收藏到生词本", "Save to vocab book")
        };

        elevated_card(pal)
            .w_full()
            .p(px(13.0))
            .gap(px(8.0))
            .when(!item.success, |c| {
                c.border_color(hex_alpha(0xE11D48, if pal.dark { 0x45 } else { 0x30 }))
            })
            // 卡片顶栏：引擎徽标 + 耗时胶囊 + 操作钮
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .items_center()
                            .gap(px(7.0))
                            .child(
                                div()
                                    .size(px(22.0))
                                    .rounded(px(R_CHIP))
                                    .bg(if item.success {
                                        pal.accent_soft
                                    } else {
                                        hex_alpha(0xE11D48, if pal.dark { 0x24 } else { 0x14 })
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        lucide_svg(
                                            if item.success { "sparkles" } else { "circle-alert" },
                                            12.5,
                                        )
                                        .text_color(if item.success {
                                            pal.accent_text
                                        } else {
                                            pal.danger
                                        }),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(disp_name),
                            )
                            .when_some(reverse_badge, |r, rev_code| {
                                let tip = reverse_tip.clone();
                                r.child(
                                    h_dir()
                                        .id(SharedString::from(format!("tr-res-rev-{idx}")))
                                        .px(px(6.0))
                                        .py(px(1.5))
                                        .rounded(px(99.0))
                                        .gap(px(3.5))
                                        .items_center()
                                        .bg(pal.accent_soft)
                                        .border_1()
                                        .border_color(pal.accent_border)
                                        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                                        .child(lucide_svg("repeat", 10.5).text_color(pal.accent_text))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.accent_text)
                                                .child(lang_display_name(&rev_code)),
                                        ),
                                )
                            })
                            .when(item.elapsed_ms > 0, |r| {
                                r.child(
                                    div()
                                        .px(px(6.0))
                                        .py(px(1.5))
                                        .rounded(px(99.0))
                                        .bg(pal.control_track)
                                        .text_size(crate::typography::fpx(TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .tabular_nums()
                                        .text_color(pal.text_muted)
                                        .child(ltr_isolate(&format!("{} ms", item.elapsed_ms))),
                                )
                            }),
                    )
                    .when(item.success, |row| {
                        row.child(
                            h_dir()
                                .items_center()
                                .gap(px(3.0))
                                .child(
                                    div()
                                        .id(SharedString::from(format!("tr-res-copy-{idx}")))
                                        .size(px(25.0))
                                        .rounded(px(R_CONTROL))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .tooltip(move |w, cx| {
                                            Tooltip::new(copy_tip.clone()).build(w, cx)
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.copy_text_with_feedback(
                                                &copy_tag_click,
                                                text_for_copy.clone(),
                                                cx,
                                            );
                                        }))
                                        .child(
                                            lucide_svg(
                                                if just_copied { "check" } else { "copy" },
                                                13.0,
                                            )
                                            .text_color(if just_copied {
                                                pal.success
                                            } else {
                                                pal.text_secondary
                                            }),
                                        ),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("tr-res-speak-{idx}")))
                                        .size(px(25.0))
                                        .rounded(px(R_CONTROL))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .bg(if speaking {
                                            pal.accent_soft
                                        } else {
                                            gpui_kit::transparent_black()
                                        })
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .tooltip(move |w, cx| {
                                            Tooltip::new(speak_tip.clone()).build(w, cx)
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let tts = tts_lang_for_code(&eff_lang);
                                            this.toggle_speak_tts(
                                                &speak_tag_click,
                                                &text_for_speak,
                                                tts,
                                                cx,
                                            );
                                        }))
                                        .child(
                                            lucide_svg(
                                                if speaking { "volume-x" } else { "volume-2" },
                                                13.0,
                                            )
                                            .text_color(if speaking {
                                                pal.accent_text
                                            } else {
                                                pal.text_secondary
                                            }),
                                        ),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("tr-res-vocab-{idx}")))
                                        .size(px(25.0))
                                        .rounded(px(R_CONTROL))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .tooltip(move |w, cx| {
                                            Tooltip::new(vocab_tip.clone()).build(w, cx)
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let word = this.source_text_cache.trim().to_string();
                                            let ph = this
                                                .dict_result
                                                .as_ref()
                                                .map(DictLookupData::primary_phonetic)
                                                .unwrap_or_default();
                                            this.toggle_vocab_entry(
                                                word,
                                                ph,
                                                text_for_vocab.clone(),
                                                String::new(),
                                                cx,
                                            );
                                        }))
                                        .child(lucide_svg("star", 13.0).text_color(
                                            if saved_vocab {
                                                gold
                                            } else {
                                                pal.text_secondary
                                            },
                                        )),
                                ),
                        )
                    }),
            )
            // 正文或单引擎柔显错误态
            .child(if item.success {
                div()
                    .w_full()
                    .whitespace_normal()
                    .text_start_dir()
                    .text_size(crate::typography::fpx(TYPE_SUBHEAD))
                    .line_height(crate::typography::spx(22.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_primary)
                    .child(item.text.clone())
                    .into_any_element()
            } else {
                let err_msg = if item.error.trim().is_empty() {
                    i18n::t_or_str("", "该翻译通道暂时不可用", "This engine is temporarily unavailable")
                } else {
                    friendly_backend_error(&item.error)
                };
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .flex_wrap()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(180.0))
                            .whitespace_normal()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(TYPE_CAPTION))
                            .line_height(crate::typography::spx(LH_CAPTION + 1.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.danger)
                            .child(err_msg),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(6.0))
                            .when(needs_key, |r| {
                                r.child(
                                    t3k_button(
                                        SharedString::from(format!("tr-cfg-key-{idx}")),
                                        i18n::t_or("", "去配置 Key", "Configure Key"),
                                        BTN_H_COMPACT,
                                    )
                                    .outline()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .px(crate::typography::spx(9.0))
                                    .rounded(px(R_CONTROL))
                                    .icon(t3k_btn_icon("settings"))
                                    .on_click(cx.listener(|this, _, _, _| {
                                        this.open_translate_settings();
                                    })),
                                )
                            })
                            .child({
                                let retry_eid = item.provider_id.clone();
                                t3k_button(
                                    SharedString::from(format!("tr-retry-{idx}")),
                                    i18n::t_or("", "重试", "Retry"),
                                    BTN_H_COMPACT,
                                )
                                .ghost()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .px(crate::typography::spx(8.0))
                                .rounded(px(R_CONTROL))
                                .icon(t3k_btn_icon("refresh-cw"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.retry_single_engine(&retry_eid, cx);
                                }))
                            }),
                    )
                    .into_any_element()
            })
    }

    pub(super) fn render_single_loading_skeleton_card(&self, eid: &str, pal: GpuiPalette) -> gpui_kit::AnyElement {
        let disp = self.resolve_engine_display_name(eid, eid);
        elevated_card(pal)
            .w_full()
            .p(px(13.0))
            .gap(px(9.0))
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(
                        h_dir()
                            .items_center()
                            .gap(px(7.0))
                            .child(Spinner::new().color(pal.accent))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(disp),
                            ),
                    )
                    .child(
                        div()
                            .text_size(crate::typography::fpx(TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(i18n::t_or("", "请求中...", "Translating...")),
                    ),
            )
            .child(
                v_flex()
                    .w_full()
                    .gap(px(6.0))
                    .child(
                        div()
                            .w_full()
                            .h(px(12.0))
                            .rounded(px(R_CHIP))
                            .bg(pal.control_track),
                    )
                    .child(
                        div()
                            .w(px(220.0))
                            .h(px(12.0))
                            .rounded(px(R_CHIP))
                            .bg(pal.control_track),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn render_results_area(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let has_any = self.dict_result.is_some()
            || !self.engine_results.is_empty()
            || !self.engine_pending.is_empty();

        // 逐引擎渐进槽位列表：已返回结果立刻呈现真实译文，仍在途的引擎独立呈现各自骨架卡
        let mut slot_cards: Vec<gpui_kit::AnyElement> = Vec::new();
        for (slot_idx, eid) in self.selected_engines.iter().enumerate() {
            if let Some(item) = self
                .engine_results
                .iter()
                .find(|r| r.provider_id.eq_ignore_ascii_case(eid))
            {
                slot_cards.push(self.render_engine_result_card(slot_idx, item, pal, cx).into_any_element());
            } else if self.engine_pending.iter().any(|p| p.eq_ignore_ascii_case(eid)) {
                slot_cards.push(self.render_single_loading_skeleton_card(eid, pal));
            }
        }
        // 兜底渲染不在 selected_engines 中的遗留结果项（如刚取消勾选前瞬间返回）
        for (extra_i, item) in self.engine_results.iter().enumerate() {
            if !self
                .selected_engines
                .iter()
                .any(|id| id.eq_ignore_ascii_case(&item.provider_id))
            {
                slot_cards.push(
                    self.render_engine_result_card(self.selected_engines.len() + extra_i, item, pal, cx)
                        .into_any_element(),
                );
            }
        }
        if slot_cards.is_empty() && self.translating {
            for eid in &self.selected_engines {
                slot_cards.push(self.render_single_loading_skeleton_card(eid, pal));
            }
        }

        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scrollbar()
            .gap(px(10.0))
            .pb(px(12.0))
            .when_some(self.dict_result.as_ref(), |col, dict| {
                col.child(self.render_dictionary_card(dict, pal, cx))
            })
            .children(slot_cards)
            .when(!self.translating && !self.dict_loading && !has_any, |col| {
                col.child(
                    elevated_card(pal)
                        .w_full()
                        .py(px(34.0))
                        .px(px(20.0))
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .size(px(40.0))
                                .rounded(px(12.0))
                                .bg(pal.accent_soft)
                                .border_1()
                                .border_color(pal.accent_border)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(lucide_svg("globe", 20.0).text_color(pal.accent_text)),
                        )
                        .child(
                            div()
                                .text_size(crate::typography::fpx(TYPE_SUBHEAD))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_primary)
                                .child(i18n::t_or(
                                    "",
                                    "多引擎并行对照翻译工作台",
                                    "Parallel Multi-Engine Translator",
                                )),
                        )
                        .child(
                            div()
                                .max_w(px(360.0))
                                .whitespace_normal()
                                .text_size(crate::typography::fpx(TYPE_CAPTION))
                                .line_height(crate::typography::spx(LH_CAPTION + 2.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_muted)
                                .child(i18n::t_or(
                                    "",
                                    "在上方输入或粘贴文本即可多引擎并发对照；输入单个英文词自动展示音标、词性释义与例句；开启右上角「监听」可随复制自动翻译。",
                                    "Type or paste text above to compare engines side by side. Single English words show phonetics & dictionary entries; toggle Watch to auto-translate clipboard.",
                                )),
                        ),
                )
            })
    }

}
