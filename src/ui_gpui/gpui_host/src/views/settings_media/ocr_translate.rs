// ─────────────────────────────────────────────────────────────────────────────
// settings_media/ocr_translate.rs — 统一翻译工作台（单一 SSOT 服务管理 + 风格/术语表）
// ─────────────────────────────────────────────────────────────────────────────

use super::*;
pub(super) use super::ocr_translate_catalog::*;

/// 解析内联热键槽位的实时显示值（单一事实源）：
/// - `hotkeys` 域尚未加载（`None` 或空对象，如离线独立预览）时，回退至 `offline_default`；
/// - `hotkeys` 域已加载且目标键存在但为空串/空白/非字符串（用户显式清空解绑）时，严格返回 `None`，绝不伪造过期默认值；
/// - `hotkeys` 域已加载为非空对象但缺失目标键时，返回 `None`（未绑定）。
pub(super) fn resolve_live_hotkey_display(
    hotkeys_domain: Option<&Value>,
    hotkey_name: &str,
    offline_default: &str,
) -> Option<String> {
    let fallback = || {
        let d = offline_default.trim();
        if d.is_empty() {
            None
        } else {
            Some(d.to_string())
        }
    };
    match hotkeys_domain.and_then(Value::as_object) {
        None => fallback(),
        Some(map) => match map.get(hotkey_name) {
            Some(val) => {
                let trimmed = val.as_str().map(str::trim).unwrap_or("");
                if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                }
            }
            None => {
                if map.is_empty() {
                    fallback()
                } else {
                    None
                }
            }
        },
    }
}

impl SettingsAppView {
    /// OCR Tab 2 (`translate`): 顶部独立翻译工作台入口 + 统一 SSOT 翻译服务与通道卡 + AI 风格/术语表
    pub(super) fn render_ocr_translate_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tr = self.domains.get("translate");
        let active_prompt_preset = tr
            .and_then(|v| v.get("promptPreset"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("accurate")
            .to_string();
        let backend_custom_prompt = tr
            .and_then(|v| v.get("customSystemPrompt"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let backend_glossary = tr
            .and_then(|v| v.get("glossaryText"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let open_win_hotkey = resolve_live_hotkey_display(
            self.domains.get("hotkeys"),
            "Open Translator",
            "Alt+Shift+T",
        );

        // 惰性创建并自动与后端同步自定义提示词及专业术语表多行编辑框
        let custom_prompt_area = self.get_or_create_textarea_bilingual(
            "tr-custom-prompt-area",
            "例如：你是一名资深技术翻译专家，请保留代码块与专有名词原文，输出地道简洁的中文译文...",
            "e.g. You are a senior technical translator. Preserve code tokens and translate naturally...",
            3,
            7,
            window,
            cx,
        );
        let glossary_area = self.get_or_create_textarea_bilingual(
            "tr-glossary-area",
            "每行一条术语映射（原词 = 译词），例如：\nWorkspace = 工作区\nSnapZones = 磁吸分屏",
            "One mapping per line (Source = Target), e.g.:\nWorkspace = Project Space\nSnapZones = Snap Layout",
            3,
            8,
            window,
            cx,
        );

        for (k, area, bval) in [
            (
                "tr-custom-prompt-area",
                &custom_prompt_area,
                backend_custom_prompt.as_str(),
            ),
            ("tr-glossary-area", &glossary_area, backend_glossary.as_str()),
        ] {
            let prev = self
                .inputs.text_input_last_backend
                .get(k)
                .map(String::as_str)
                .unwrap_or("");
            if prev != bval {
                let ui_now = area.read(cx).value().to_string();
                if ui_now == prev || ui_now.is_empty() {
                    let nv = bval.to_string();
                    area.update(cx, |s, cx| s.set_value(nv, window, cx));
                }
                self.inputs.text_input_last_backend
                    .insert(k.to_string(), bval.to_string());
            }
        }

        let glossary_line_count = glossary_area
            .read(cx)
            .value()
            .lines()
            .filter(|line| line.contains('=') && !line.trim().starts_with('#'))
            .count();

        v_flex()
            .gap(px(12.0))
            // 1. 顶部高定快捷卡片：直开独立翻译工作台 + 实时快捷键键帽
            .child(
                gradient_hero_card(pal)
                    .p(px(14.0))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(12.0))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w(px(240.0))
                                    .gap(px(10.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .size(px(36.0))
                                            .flex_shrink_0()
                                            .rounded(px(10.0))
                                            .bg(pal.accent_soft)
                                            .border_1()
                                            .border_color(pal.accent_border)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                lucide_svg("globe", 18.0)
                                                    .text_color(pal.accent_text),
                                            ),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .items_start_dir()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_SUBHEAD,
                                                    ))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::t_or(
                                                        "",
                                                        "独立多引擎对照翻译工作台",
                                                        "Standalone Multi-Engine Translator",
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::tr_zh_str(
                                                        "下方翻译通道与互译语种同时作用于「全局划词翻译」、「无弹窗原位替换」与「截屏原位译图」。",
                                                    )),
                                            ),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(match open_win_hotkey.as_deref() {
                                        Some(hk) => kbd_combo_compact(hk, pal).into_any_element(),
                                        None => div()
                                            .px(px(5.0))
                                            .py(px(2.5))
                                            .flex_shrink_0()
                                            .rounded(px(R_CHIP))
                                            .bg(pal.surface_elevated)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .child(hotkey_empty_prompt(
                                                i18n::t_or("", "未绑定", "Unbound"),
                                                pal,
                                            ))
                                            .into_any_element(),
                                    })
                                    .child(
                                        std_button(
                                            "tr-open-standalone-win",
                                            i18n::t_or(
                                                "",
                                                "打开独立翻译窗口",
                                                "Open Translator Window",
                                            ),
                                            BTN_H_STANDARD,
                                        )
                                        .primary()
                                        .flex_shrink_0()
                                        .icon(t3k_btn_icon("external-link"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if is_ipc_connected() {
                                                this.invoke_host_action(
                                                    "translate.openWindow",
                                                    json!({}),
                                                    i18n::t_or_str(
                                                        "",
                                                        "已打开独立翻译窗口",
                                                        "Opened standalone translator window",
                                                    ),
                                                    cx,
                                                );
                                            } else {
                                                push_host_command(HostUiCommand::ShowTranslator {
                                                    initial_text: None,
                                                    auto_translate: false,
                                                });
                                            }
                                        })),
                                    ),
                            ),
                    ),
            )
            // 2. 统一翻译服务与通道工作台（单一事实源：免费聚合双源 + 已配置槽位 + 分组目录 + 多引擎并行对照）
            .child(self.render_translate_profiles_card(pal, is_narrow, window, cx))
            // 3. AI 翻译风格预设高定卡片
            .child({
                let prompt_area_save = custom_prompt_area.clone();
                let is_custom_prompt = active_prompt_preset.eq_ignore_ascii_case("custom");
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(
                                        lucide_svg("sparkles", 15.0).text_color(pal.accent_text),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_SUBHEAD,
                                            ))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::t_or(
                                                "",
                                                "AI 翻译风格预设",
                                                "AI Translation Style Preset",
                                            )),
                                    ),
                            ),
                    )
                    // 6 档场景预设分段芯片
                    .child(
                        v_flex()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::t_or(
                                        "",
                                        "场景风格预设（作用于 Index-Translate / OpenAI / Claude 通道）",
                                        "Style Preset (applies to Index-Translate / OpenAI / Claude)",
                                    )),
                            )
                            .child(
                                h_dir()
                                    .w_full()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                    .children(TRANSLATE_PROMPT_PRESETS.iter().map(
                                        |&(pid, lzh, len)| {
                                            let active =
                                                active_prompt_preset.eq_ignore_ascii_case(pid);
                                            selectable_chip(
                                                SharedString::from(format!("tr-preset-{pid}")),
                                                i18n::t_or_str("", lzh, len),
                                                active,
                                                pal,
                                            )
                                            .on_click(cx.listener(
                                                move |this, _, _, cx| {
                                                    let dom = this
                                                        .domains
                                                        .entry("translate".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "promptPreset",
                                                        json!(pid),
                                                    );
                                                    this.invoke_host_action_and_refresh(
                                                        "translate.updateSettings",
                                                        json!({ "promptPreset": pid }),
                                                        i18n::t_or_str(
                                                            "",
                                                            "已更新 AI 翻译场景风格预设",
                                                            "Updated AI translation style preset",
                                                        ),
                                                        "ocr",
                                                        cx,
                                                    );
                                                },
                                            ))
                                        },
                                    )),
                            ),
                    )
                    // 自定义 System Prompt（仅选中 custom 时渐进展开）
                    .when(is_custom_prompt, |card| {
                        let p_save = prompt_area_save.clone();
                        card.child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .p(px(12.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(8.0))
                                .child(
                                    h_dir()
                                        .w_full()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(
                                                    crate::typography::TYPE_CAPTION,
                                                ))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .child(i18n::t_or(
                                                    "",
                                                    "自定义系统提示词 (System Prompt)",
                                                    "Custom System Prompt",
                                                )),
                                        )
                                        .child(
                                            std_button(
                                                "tr-save-custom-prompt",
                                                i18n::t_or("", "保存提示词", "Save Prompt"),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .icon(t3k_btn_icon("check"))
                                            .on_click(cx.listener(
                                                move |this, _, _, cx| {
                                                    let val = p_save.read(cx).value().to_string();
                                                    this.inputs.text_input_last_backend.insert(
                                                        "tr-custom-prompt-area".into(),
                                                        val.clone(),
                                                    );
                                                    let dom = this
                                                        .domains
                                                        .entry("translate".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "customSystemPrompt",
                                                        json!(val),
                                                    );
                                                    this.invoke_host_action_and_refresh(
                                                        "translate.updateSettings",
                                                        json!({
                                                            "promptPreset": "custom",
                                                            "customSystemPrompt": val,
                                                        }),
                                                        i18n::t_or_str(
                                                            "",
                                                            "已保存自定义翻译系统提示词",
                                                            "Saved custom translation system prompt",
                                                        ),
                                                        "ocr",
                                                        cx,
                                                    );
                                                },
                                            )),
                                        ),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .child(t3k_textarea(&custom_prompt_area)),
                                ),
                        )
                    })
            })
            // 4. 专业术语表独立折叠卡（未填术语时默认折叠显著减重翻译页纵高，已填时默认展开）
            .child({
                let glossary_open = self
                    .ui_flags
                    .get("tr_glossary_open")
                    .copied()
                    .unwrap_or(glossary_line_count > 0);
                let glossary_area_save = glossary_area.clone();
                let glossary_badge = if glossary_line_count > 0 {
                    SharedString::from(fmt_bilingual(
                        "{{count}} 条术语",
                        "{{count}} terms",
                        &[("count", &glossary_line_count.to_string())],
                    ))
                } else {
                    i18n::t_or("", "未填写", "Empty")
                };
                let glossary_body = glossary_open.then(|| {
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .p(px(16.0))
                        .gap(px(10.0))
                        .child(
                            h_dir()
                                .w_full()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(i18n::t_or(
                                            "",
                                            "每行一条映射，格式为「术语 = 译文」（以 # 开头视为注释），例如：Workspace = 工作区",
                                            "One entry per line using 'Term = Translation' (lines starting with # are comments), e.g. Workspace = Project Space",
                                        )),
                                )
                                .child(
                                    std_button(
                                        "tr-save-glossary",
                                        i18n::t_or("", "保存术语表", "Save Glossary"),
                                        BTN_H_COMPACT,
                                    )
                                    .outline()
                                    .flex_shrink_0()
                                    .icon(t3k_btn_icon("check"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let val =
                                            glossary_area_save.read(cx).value().to_string();
                                        this.inputs.text_input_last_backend.insert(
                                            "tr-glossary-area".into(),
                                            val.clone(),
                                        );
                                        let dom = this
                                            .domains
                                            .entry("translate".to_string())
                                            .or_insert_with(|| json!({}));
                                        write_dotted_value(dom, "glossaryText", json!(val));
                                        this.invoke_host_action_and_refresh(
                                            "translate.updateSettings",
                                            json!({ "glossaryText": val }),
                                            i18n::t_or_str(
                                                "",
                                                "已保存专业术语表",
                                                "Saved custom translation glossary",
                                            ),
                                            "ocr",
                                            cx,
                                        );
                                    })),
                                ),
                        )
                        .child(div().w_full().min_w_0().child(t3k_textarea(&glossary_area)))
                        .into_any_element()
                });
                collapsible_section_card(
                    "tr-glossary-toggle",
                    "book-open",
                    i18n::t_or(
                        "",
                        "专业术语表（强制统一译名）",
                        "Custom Glossary (Enforce Exact Terms)",
                    ),
                    Some(i18n::t_or(
                        "",
                        "配置 AI 翻译固定词条对照，按需点击展开编辑",
                        "Define fixed terminology mappings for AI translation; click to expand",
                    )),
                    Some(glossary_badge),
                    glossary_open,
                    pal,
                    cx.listener(move |this, _, _, cx| {
                        let cur = this
                            .ui_flags
                            .get("tr_glossary_open")
                            .copied()
                            .unwrap_or(glossary_line_count > 0);
                        this.ui_flags.insert("tr_glossary_open".into(), !cur);
                        cx.notify();
                    }),
                    glossary_body,
                )
            })
    }

    /// 统一提交免费聚合双源模式切换与首选引擎持久化（显式清空 activeProfileId，原子回写后端权威快照）
    fn apply_free_auto_channel_switch(
        &mut self,
        primary: &str,
        ok_toast: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let normalized_primary = if primary.eq_ignore_ascii_case("google") {
            "google"
        } else {
            "edge"
        };
        let payload = build_switch_free_auto_payload(normalized_primary);
        let dom = self
            .domains
            .entry("translate".to_string())
            .or_insert_with(|| json!({}));
        write_dotted_value(dom, "activeProfileId", json!(""));
        write_dotted_value(dom, "provider", json!("free_auto"));
        write_dotted_value(dom, "freePrimary", json!(normalized_primary));
        self.call_rpc_media_cb(
            "translate.updateSettings",
            payload,
            6000,
            window,
            cx,
            move |view, resp, _, _| {
                let ok = resp.get("success").and_then(Value::as_bool).unwrap_or(true);
                if !ok {
                    let err = resp
                        .get("error")
                        .and_then(Value::as_str)
                        .map(friendly_backend_error)
                        .unwrap_or_else(|| {
                            i18n::t_or_str(
                                "",
                                "切换免费聚合双源失败",
                                "Failed to switch to Free Dual Auto",
                            )
                        });
                    view.toast_text = Some((err, true));
                    return;
                }
                if let Some(s) = resp.get("settings") {
                    view.domains.insert("translate".into(), s.clone());
                }
                view.toast_text = Some((ok_toast, false));
            },
        );
    }

    /// 渲染「免费聚合双源（自动兜底）」一等公民主模式卡片（与下方独立槽位严格单源互斥）
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_free_auto_mode_card(
        &mut self,
        is_active: bool,
        free_primary: &str,
        target_lang: &str,
        secondary_lang: &str,
        timeout_sec: i64,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        const FREE_AUTO_TEST_KEY: &str = "__free_auto__";
        let test_flag_key = format!("tr_prof_testing:{FREE_AUTO_TEST_KEY}");
        let test_res_key = format!("tr_prof_test_res:{FREE_AUTO_TEST_KEY}");
        let is_testing = self.ui_flags.get(&test_flag_key).copied().unwrap_or(false);
        let test_res = self.ui_values.get(&test_res_key).cloned();
        let edge_first = !free_primary.eq_ignore_ascii_case("google");
        let cur_primary = if edge_first { "edge" } else { "google" }.to_string();
        let primary_for_use = cur_primary.clone();
        let primary_for_test = cur_primary;
        let target_for_test = target_lang.to_string();
        let secondary_for_test = secondary_lang.to_string();

        let mut card = v_flex()
            .id("tr-mode-free-auto")
            .w_full()
            .min_w_0()
            .p(px(12.0))
            .rounded(px(R_CARD))
            .bg(if is_active {
                pal.accent_soft
            } else {
                pal.surface_elevated
            })
            .border(px(if is_active { 1.5 } else { 1.0 }))
            .border_color(if is_active {
                pal.accent
            } else {
                pal.border_hairline
            })
            .gap(px(9.0))
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(220.0))
                            .items_start_dir()
                            .gap(px(3.0))
                            .child(
                                h_dir()
                                    .gap(px(6.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(div().size(px(7.5)).rounded(px(99.0)).bg(if is_active {
                                        pal.success
                                    } else {
                                        pal.accent
                                    }))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_BODY,
                                            ))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::t_or(
                                                "",
                                                "免费聚合双源（自动兜底）",
                                                "Free Dual Auto (Auto-Failover)",
                                            )),
                                    )
                                    .child(micro_tag(
                                        i18n::t_or_str("", "免 Key · 容灾", "Keyless · Failover"),
                                        true,
                                        pal,
                                    ))
                                    .when(is_active, |r| {
                                        r.child(status_pill(
                                            pal.success,
                                            i18n::t_or("", "当前主通道", "Primary"),
                                            pal,
                                        ))
                                    }),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_str(
                                        "Microsoft Edge / Google 免费双通道自动故障切换",
                                    )),
                            ),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .items_center()
                            .flex_wrap()
                            .gap(px(6.0))
                            .when(!is_active, |r| {
                                r.child(
                                    std_button(
                                        "tr-mode-free-auto-use",
                                        i18n::t_or("", "设为当前", "Set Active"),
                                        BTN_H_COMPACT,
                                    )
                                    .outline()
                                    .icon(t3k_btn_icon("star"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.apply_free_auto_channel_switch(
                                            &primary_for_use,
                                            i18n::tr_zh_str("已切换为免费聚合（自动兜底）双源通道"),
                                            window,
                                            cx,
                                        );
                                    })),
                                )
                            })
                            .child(
                                std_button(
                                    "tr-mode-free-auto-test",
                                    if is_testing {
                                        i18n::t_or("", "测速中...", "Testing...")
                                    } else {
                                        i18n::t_or("", "测试连接", "Test")
                                    },
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .disabled(is_testing)
                                .icon(t3k_btn_icon("zap"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let tf = format!("tr_prof_testing:{FREE_AUTO_TEST_KEY}");
                                    let tr_k = format!("tr_prof_test_res:{FREE_AUTO_TEST_KEY}");
                                    this.ui_flags.insert(tf.clone(), true);
                                    this.ui_values.remove(&tr_k);
                                    cx.notify();
                                    let payload = json!({
                                        "activeProfileId": "",
                                        "provider": "free_auto",
                                        "freePrimary": primary_for_test,
                                        "targetLang": target_for_test,
                                        "secondaryTargetLang": secondary_for_test,
                                        "timeoutSec": timeout_sec,
                                    });
                                    this.call_rpc_media_cb(
                                        "translate.testConnection",
                                        payload,
                                        (timeout_sec.max(5) as u64 + 5) * 1000,
                                        window,
                                        cx,
                                        move |view, resp, _, _| {
                                            view.ui_flags.insert(tf.clone(), false);
                                            view.ui_values.insert(tr_k.clone(), resp.clone());
                                            let ok = resp
                                                .get("success")
                                                .and_then(Value::as_bool)
                                                .unwrap_or(false);
                                            let ms = resp
                                                .get("elapsedMs")
                                                .and_then(Value::as_i64)
                                                .unwrap_or(0);
                                            if ok {
                                                view.toast_text = Some((
                                                    i18n::tr_zh_fmt_str(
                                                        "翻译通道探测通过，耗时 {{ms}} ms",
                                                        &[("ms", &ms.to_string())],
                                                    ),
                                                    false,
                                                ));
                                            } else {
                                                let err = resp
                                                    .get("errorMessage")
                                                    .or_else(|| resp.get("errorCode"))
                                                    .or_else(|| resp.get("error"))
                                                    .and_then(Value::as_str)
                                                    .map(friendly_backend_error)
                                                    .unwrap_or_else(|| {
                                                        i18n::tr_zh_str("翻译连通性测试失败")
                                                    });
                                                view.toast_text = Some((err, true));
                                            }
                                        },
                                    );
                                })),
                            ),
                    ),
            )
            // 首选引擎快捷切换栏（Edge 优先 / Google 优先；点击即激活免费聚合双源模式并持久化）
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_secondary)
                            .child(i18n::tr_zh_str("优先尝试引擎（失败自动秒切备用源）")),
                    )
                    .child(
                        segmented_track(pal)
                            .child(
                                segmented_item(
                                    "tr-dual-edge",
                                    i18n::tr_zh_str("Microsoft Edge 优先"),
                                    edge_first,
                                    26.0,
                                    pal,
                                )
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.apply_free_auto_channel_switch(
                                        "edge",
                                        i18n::tr_zh_str("已设 Edge 为免费双源优先引擎"),
                                        window,
                                        cx,
                                    );
                                })),
                            )
                            .child(
                                segmented_item(
                                    "tr-dual-google",
                                    i18n::tr_zh_str("Google 优先"),
                                    !edge_first,
                                    26.0,
                                    pal,
                                )
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.apply_free_auto_channel_switch(
                                        "google",
                                        i18n::tr_zh_str("已设 Google 为免费双源优先引擎"),
                                        window,
                                        cx,
                                    );
                                })),
                            ),
                    ),
            );

        if let Some(res) = test_res {
            card = card.child(Self::render_translate_test_result_strip(&res, pal));
        }

        card
    }

    /// 通用翻译连通测试原地回显条（免费聚合双源卡与所有服务槽位卡共享单一事实源视觉呈现）
    pub(super) fn render_translate_test_result_strip(res: &Value, pal: GpuiPalette) -> impl IntoElement {
        let ok = res.get("success").and_then(Value::as_bool).unwrap_or(false);
        let used = res
            .get("providerUsed")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let elapsed = res.get("elapsedMs").and_then(Value::as_i64);
        let sample = res
            .get("sampleOutput")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let err_msg = res
            .get("errorMessage")
            .or_else(|| res.get("errorCode"))
            .or_else(|| res.get("error"))
            .and_then(Value::as_str)
            .map(friendly_backend_error)
            .unwrap_or_else(|| i18n::tr_zh_str("连接探测失败"));
        h_dir()
            .w_full()
            .px(px(10.0))
            .py(px(7.0))
            .rounded(px(R_CONTROL))
            .bg(pal.surface_bg)
            .border_1()
            .border_color(if ok { pal.border_subtle } else { pal.danger })
            .gap(px(7.0))
            .items_center()
            .flex_wrap()
            .child(status_pill(
                if ok { pal.success } else { pal.danger },
                if ok {
                    i18n::tr_zh_str("连通正常")
                } else {
                    i18n::tr_zh_str("探测失败")
                },
                pal,
            ))
            .when(!used.is_empty(), |r| {
                r.child(inline_code_pill(
                    friendly_translate_provider_label(&used),
                    pal,
                ))
            })
            .when_some(elapsed.filter(|&e| e >= 0), |r, ms| {
                r.child(inline_code_pill(format!("{ms} ms"), pal))
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(120.0))
                    .whitespace_normal()
                    .text_start_dir()
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if ok { pal.text_secondary } else { pal.danger })
                    .child(if ok && !sample.is_empty() {
                        format!("Hello, Tools3000! -> {sample}")
                    } else if ok {
                        i18n::tr_zh_str("接口握手成功，通道可用。")
                    } else {
                        err_msg
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_translator_hotkey_respects_explicit_empty_unbind_and_offline_fallback() {
        // 1. 离线独立预览（hotkeys 域尚未加载或为空占位对象）回退默认值 Alt+Shift+T
        assert_eq!(
            resolve_live_hotkey_display(None, "Open Translator", "Alt+Shift+T"),
            Some("Alt+Shift+T".to_string())
        );
        assert_eq!(
            resolve_live_hotkey_display(Some(&json!({})), "Open Translator", "Alt+Shift+T"),
            Some("Alt+Shift+T".to_string())
        );

        // 2. 用户显式清空/解绑（存在键且为空串/空白/null）严禁伪造过期默认值 Alt+Shift+T
        assert_eq!(
            resolve_live_hotkey_display(
                Some(&json!({ "Open Translator": "" })),
                "Open Translator",
                "Alt+Shift+T"
            ),
            None
        );
        assert_eq!(
            resolve_live_hotkey_display(
                Some(&json!({ "Open Translator": "   " })),
                "Open Translator",
                "Alt+Shift+T"
            ),
            None
        );
        assert_eq!(
            resolve_live_hotkey_display(
                Some(&json!({ "Open Translator": Value::Null })),
                "Open Translator",
                "Alt+Shift+T"
            ),
            None
        );

        // 3. 已加载非空热键域但缺失目标键时返回未绑定（None）
        assert_eq!(
            resolve_live_hotkey_display(
                Some(&json!({ "Screenshot": "Alt+A" })),
                "Open Translator",
                "Alt+Shift+T"
            ),
            None
        );

        // 4. 正常绑定或自定义改键时原样裁剪返回
        assert_eq!(
            resolve_live_hotkey_display(
                Some(&json!({ "Open Translator": " Ctrl+Alt+T " })),
                "Open Translator",
                "Alt+Shift+T"
            ),
            Some("Ctrl+Alt+T".to_string())
        );
        assert_eq!(
            resolve_live_hotkey_display(None, "Open Translator", "   "),
            None
        );
    }
}
