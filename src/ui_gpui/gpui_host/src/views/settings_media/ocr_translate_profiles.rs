// ─────────────────────────────────────────────────────────────────────────────
// settings_media/ocr_translate_profiles.rs — 已配置翻译服务卡片、分组添加面板与编辑测速
// ─────────────────────────────────────────────────────────────────────────────

use super::*;
use super::ocr_translate_catalog::*;

impl SettingsAppView {
    /// 渲染「已配置翻译服务」管理卡片、页内分组添加面板与多引擎并行对照勾选区
    pub(super) fn render_translate_profiles_card(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let locale = i18n::locale_code();
        let tr = self.domains.get("translate").cloned();
        let profiles = parse_translate_profiles(tr.as_ref());
        let active_profile_id = tr
            .as_ref()
            .and_then(|v| v.get("activeProfileId"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let compare_engines: Vec<String> = tr
            .as_ref()
            .and_then(|v| v.get("compareEngines"))
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_else(|| {
                vec![
                    "index_translate".to_string(),
                    "edge_free".to_string(),
                    "google_free".to_string(),
                ]
            });
        let target_lang = tr
            .as_ref()
            .and_then(|v| v.get("targetLang"))
            .and_then(Value::as_str)
            .unwrap_or("zh-Hans")
            .to_string();
        let secondary_lang = tr
            .as_ref()
            .and_then(|v| v.get("secondaryTargetLang"))
            .and_then(Value::as_str)
            .unwrap_or("en")
            .to_string();
        let timeout_sec = tr
            .as_ref()
            .and_then(|v| v.get("timeoutSec"))
            .and_then(Value::as_i64)
            .unwrap_or(15);

        let picker_open = self
            .ui_flags
            .get("tr_add_picker_open")
            .copied()
            .unwrap_or(false);
        let editing_id = self
            .ui_strings
            .get("tr_editing_profile_id")
            .cloned()
            .unwrap_or_default();
        let locale_badge = if is_zh_cn_locale(&locale) {
            i18n::t_or_str("", "已按简体中文优化排序", "Sorted for Simplified Chinese")
        } else {
            i18n::t_or_str("", "已按当前语言智能排序", "Sorted for current locale")
        };

        let mut card = elevated_card(pal)
            .p(px(16.0))
            .gap(px(12.0))
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .gap(px(7.0))
                            .items_center()
                            .flex_wrap()
                            .child(lucide_svg("sliders-horizontal", 15.0).text_color(pal.accent_text))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(i18n::t_or("", "已配置翻译服务", "Configured Translation Services")),
                            )
                            .child(status_pill(
                                pal.accent,
                                fmt_bilingual(
                                    "{{count}} 个槽位",
                                    "{{count}} profiles",
                                    &[("count", &profiles.len().to_string())],
                                ),
                                pal,
                            ))
                            .child(micro_tag(locale_badge, false, pal)),
                    )
                    .child(
                        std_button(
                            "tr-add-profile-toggle",
                            if picker_open {
                                i18n::t_or("", "收起服务目录", "Close Catalog")
                            } else {
                                i18n::t_or("", "+ 添加翻译服务", "+ Add Service")
                            },
                            BTN_H_COMPACT,
                        )
                        .when(!picker_open, |b| b.primary())
                        .when(picker_open, |b| b.outline())
                        .icon(t3k_btn_icon(if picker_open { "x" } else { "plus" }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.ui_flags
                                .insert("tr_add_picker_open".into(), !picker_open);
                            cx.notify();
                        })),
                    ),
            );

        // 1. 页内分组添加翻译服务面板
        if picker_open {
            card = card.child(self.render_translate_add_picker(&locale, &profiles, &active_profile_id, pal, is_narrow, window, cx));
        }

        // 2. 已配置服务卡片列表
        if profiles.is_empty() {
            card = card.child(
                v_flex()
                    .w_full()
                    .p(px(14.0))
                    .rounded(px(R_CONTROL))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_secondary)
                            .child(i18n::t_or(
                                "",
                                "暂无独立服务槽位，点击右上角「+ 添加翻译服务」创建互不干扰的多账号配置，或直接使用下方快捷通道。",
                                "No isolated service profiles yet. Click \"+ Add Service\" above to add accounts without credential conflicts, or use the quick channels below.",
                            )),
                    ),
            );
        } else {
            let mut list_col = v_flex().w_full().min_w_0().gap(px(8.0));
            for prof in &profiles {
                let is_active = !active_profile_id.is_empty() && active_profile_id == prof.id;
                let is_editing = editing_id == prof.id;
                let badge = profile_badge_label(prof, &locale);
                let kind_lbl = profile_kind_label(&prof.kind);
                let test_flag_key = format!("tr_prof_testing:{}", prof.id);
                let test_res_key = format!("tr_prof_test_res:{}", prof.id);
                let is_testing = self.ui_flags.get(&test_flag_key).copied().unwrap_or(false);
                let test_res = self.ui_values.get(&test_res_key).cloned();

                let summary = {
                    let mut parts = vec![kind_lbl];
                    if !prof.model.trim().is_empty() {
                        parts.push(prof.model.trim().to_string());
                    }
                    if !prof.region.trim().is_empty() {
                        parts.push(prof.region.trim().to_string());
                    }
                    if !prof.base_url.trim().is_empty() {
                        let short = prof
                            .base_url
                            .trim()
                            .trim_start_matches("https://")
                            .trim_start_matches("http://");
                        parts.push(short.to_string());
                    }
                    parts.join(" · ")
                };

                let title_disp = if prof.display_name.trim().is_empty() {
                    profile_kind_label(&prof.kind)
                } else {
                    prof.display_name.trim().to_string()
                };

                let pid_active = prof.id.clone();
                let pid_toggle = prof.id.clone();
                let pid_edit = prof.id.clone();
                let pid_del = prof.id.clone();
                let pid_test = prof.id.clone();
                let prof_for_test = prof.clone();
                let profiles_for_toggle = profiles.clone();
                let profiles_for_del = profiles.clone();
                let active_for_del = active_profile_id.clone();
                let title_for_toast = title_disp.clone();
                let target_for_test = target_lang.clone();
                let secondary_for_test = secondary_lang.clone();

                let mut prof_card = v_flex()
                    .w_full()
                    .min_w_0()
                    .p(px(12.0))
                    .rounded(px(R_CARD))
                    .bg(if is_active {
                        pal.accent_soft
                    } else {
                        pal.surface_elevated
                    })
                    .border(px(if is_active || is_editing { 1.5 } else { 1.0 }))
                    .border_color(if is_active {
                        pal.accent
                    } else if is_editing {
                        pal.accent_border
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
                                    .min_w(px(200.0))
                                    .items_start_dir()
                                    .gap(px(3.0))
                                    .child(
                                        h_dir()
                                            .gap(px(6.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                div().size(px(7.5)).rounded(px(99.0)).bg(if !prof.enabled {
                                                    pal.text_muted
                                                } else if is_active {
                                                    pal.success
                                                } else {
                                                    pal.accent
                                                }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(title_disp.clone()),
                                            )
                                            .child(micro_tag(badge, prof.kind.eq_ignore_ascii_case("index_translate") || prof.kind.eq_ignore_ascii_case("edge_free") || prof.kind.eq_ignore_ascii_case("google_free"), pal))
                                            .when(is_active, |r| {
                                                r.child(status_pill(
                                                    pal.success,
                                                    i18n::t_or("", "当前主通道", "Primary"),
                                                    pal,
                                                ))
                                            })
                                            .when(prof.has_api_key, |r| {
                                                let masked = if prof.api_key_masked.is_empty() {
                                                    i18n::t_or_str("", "已存 Key", "Key Saved")
                                                } else {
                                                    prof.api_key_masked.clone()
                                                };
                                                r.child(inline_code_pill(masked, pal))
                                            })
                                            .when(prof.has_app_id, |r| {
                                                let masked = if prof.app_id_masked.is_empty() {
                                                    i18n::t_or_str("", "已存 ID", "ID Saved")
                                                } else {
                                                    prof.app_id_masked.clone()
                                                };
                                                r.child(inline_code_pill(masked, pal))
                                            }),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .whitespace_normal()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(ltr_isolate(&summary)),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .items_center()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                    .when(!is_active && prof.enabled, |r| {
                                        let name_ok = title_for_toast.clone();
                                        r.child(
                                            std_button(
                                                SharedString::from(format!("tr-prof-use-{}", prof.id)),
                                                i18n::t_or("", "设为当前", "Set Active"),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .icon(t3k_btn_icon("star"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let dom = this
                                                    .domains
                                                    .entry("translate".to_string())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(
                                                    dom,
                                                    "activeProfileId",
                                                    json!(pid_active),
                                                );
                                                this.invoke_host_action_and_refresh(
                                                    "translate.updateSettings",
                                                    json!({ "activeProfileId": pid_active }),
                                                    fmt_bilingual(
                                                        "已将「{{name}}」设为当前主翻译通道",
                                                        "Set \"{{name}}\" as primary translator",
                                                        &[("name", &name_ok)],
                                                    ),
                                                    "ocr",
                                                    cx,
                                                );
                                            })),
                                        )
                                    })
                                    .child(
                                        std_button(
                                            SharedString::from(format!("tr-prof-test-{}", prof.id)),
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
                                            let tf = format!("tr_prof_testing:{pid_test}");
                                            let tr_k = format!("tr_prof_test_res:{pid_test}");
                                            this.ui_flags.insert(tf.clone(), true);
                                            this.ui_values.remove(&tr_k);
                                            cx.notify();
                                            let payload = json!({
                                                "profileId": pid_test,
                                                "profile": profile_metadata_json(&prof_for_test),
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
                                    )
                                    .child(
                                        std_button(
                                            SharedString::from(format!("tr-prof-edit-{}", prof.id)),
                                            if is_editing {
                                                i18n::t_or("", "收起", "Hide")
                                            } else {
                                                i18n::t_or("", "编辑", "Edit")
                                            },
                                            BTN_H_COMPACT,
                                        )
                                        .when(is_editing, |b| b.primary())
                                        .when(!is_editing, |b| b.outline())
                                        .icon(t3k_btn_icon(if is_editing { "chevron-up" } else { "pencil" }))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if is_editing {
                                                this.ui_strings.remove("tr_editing_profile_id");
                                            } else {
                                                this.ui_strings.insert(
                                                    "tr_editing_profile_id".into(),
                                                    pid_edit.clone(),
                                                );
                                            }
                                            cx.notify();
                                        })),
                                    )
                                    .child(
                                        Switch::new(SharedString::from(format!("tr-prof-en-{}", prof.id)))
                                            .checked(prof.enabled)
                                            .on_change(cx.listener(move |this, next, window, cx| {
                                                let mut next_profs = profiles_for_toggle.clone();
                                                for p in &mut next_profs {
                                                    if p.id == pid_toggle {
                                                        p.enabled = *next;
                                                    }
                                                }
                                                let write_arr = build_profiles_write_payload(
                                                    &next_profs,
                                                    "",
                                                    None,
                                                    false,
                                                    None,
                                                    false,
                                                );
                                                let dom = this
                                                    .domains
                                                    .entry("translate".to_string())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(dom, "profiles", write_arr.clone());
                                                this.call_rpc_media_cb(
                                                    "translate.updateSettings",
                                                    json!({ "profiles": write_arr }),
                                                    6000,
                                                    window,
                                                    cx,
                                                    |view, resp, _, _| {
                                                        let ok = resp
                                                            .get("success")
                                                            .and_then(Value::as_bool)
                                                            .unwrap_or(true);
                                                        if !ok {
                                                            let err = resp
                                                                .get("error")
                                                                .and_then(Value::as_str)
                                                                .map(friendly_backend_error)
                                                                .unwrap_or_else(|| {
                                                                    i18n::t_or_str("", "更新服务状态失败", "Failed to update service status")
                                                                });
                                                            view.toast_text = Some((err, true));
                                                            return;
                                                        }
                                                        if let Some(s) = resp.get("settings") {
                                                            view.domains.insert("translate".into(), s.clone());
                                                        }
                                                    },
                                                );
                                            })),
                                    )
                                    .child(
                                        media_flat_trash_button(
                                            SharedString::from(format!("tr-prof-del-{}", prof.id)),
                                            i18n::t_or("", "删除此翻译服务", "Delete this service"),
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let next_profs: Vec<TranslateProfileItem> = profiles_for_del
                                                .iter()
                                                .filter(|p| p.id != pid_del)
                                                .cloned()
                                                .collect();
                                            let next_active = if active_for_del == pid_del {
                                                next_profs
                                                    .iter()
                                                    .find(|p| p.enabled)
                                                    .map(|p| p.id.clone())
                                                    .unwrap_or_default()
                                            } else {
                                                active_for_del.clone()
                                            };
                                            let write_arr = build_profiles_write_payload(
                                                &next_profs,
                                                "",
                                                None,
                                                false,
                                                None,
                                                false,
                                            );
                                            // 清理该槽位的本地输入句柄与测速缓存，严防凭据残留
                                            for suffix in ["name", "url", "model", "region", "appid", "apikey"] {
                                                let key = format!("tr-prof-{pid_del}-{suffix}");
                                                this.text_inputs.remove(&key);
                                                this.text_input_last_backend.remove(&key);
                                            }
                                            this.ui_flags.remove(&format!("tr_prof_testing:{pid_del}"));
                                            this.ui_values.remove(&format!("tr_prof_test_res:{pid_del}"));
                                            if this
                                                .ui_strings
                                                .get("tr_editing_profile_id")
                                                .map(String::as_str)
                                                == Some(pid_del.as_str())
                                            {
                                                this.ui_strings.remove("tr_editing_profile_id");
                                            }
                                            let dom = this
                                                .domains
                                                .entry("translate".to_string())
                                                .or_insert_with(|| json!({}));
                                            write_dotted_value(dom, "profiles", write_arr.clone());
                                            write_dotted_value(dom, "activeProfileId", json!(next_active));
                                            this.call_rpc_media_cb(
                                                "translate.updateSettings",
                                                json!({
                                                    "profiles": write_arr,
                                                    "activeProfileId": next_active,
                                                }),
                                                6000,
                                                window,
                                                cx,
                                                |view, resp, _, _| {
                                                    let ok = resp
                                                        .get("success")
                                                        .and_then(Value::as_bool)
                                                        .unwrap_or(true);
                                                    if !ok {
                                                        let err = resp
                                                            .get("error")
                                                            .and_then(Value::as_str)
                                                            .map(friendly_backend_error)
                                                            .unwrap_or_else(|| {
                                                                i18n::t_or_str("", "删除翻译服务失败", "Failed to delete service")
                                                            });
                                                        view.toast_text = Some((err, true));
                                                        return;
                                                    }
                                                    if let Some(s) = resp.get("settings") {
                                                        view.domains.insert("translate".into(), s.clone());
                                                    }
                                                    view.toast_text = Some((
                                                        i18n::t_or_str("", "已删除翻译服务槽位", "Deleted translation service profile"),
                                                        false,
                                                    ));
                                                },
                                            );
                                        })),
                                    ),
                            ),
                    );

                // 单槽位测试连接结果就地回显
                if let Some(res) = test_res {
                    let ok = res.get("success").and_then(Value::as_bool).unwrap_or(false);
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
                    prof_card = prof_card.child(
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
                            ),
                    );
                }

                // 展开单槽位专属参数编辑表单
                if is_editing {
                    prof_card = prof_card.child(self.render_translate_profile_editor(
                        prof,
                        &profiles,
                        &target_lang,
                        &secondary_lang,
                        timeout_sec,
                        pal,
                        is_narrow,
                        window,
                        cx,
                    ));
                }

                list_col = list_col.child(prof_card);
            }
            card = card.child(list_col);
        }

        // 3. 多引擎并行对照勾选区（最多 4 家，优先从已配置 profiles 中选取 profile.id）
        let compare_options: Vec<(String, String, bool)> = if !profiles.is_empty() {
            profiles
                .iter()
                .filter(|p| p.enabled)
                .map(|p| {
                    let lbl = if p.display_name.trim().is_empty() {
                        profile_kind_label(&p.kind)
                    } else {
                        p.display_name.trim().to_string()
                    };
                    let checked = compare_engines.iter().any(|c| c == &p.id);
                    (p.id.clone(), lbl, checked)
                })
                .collect()
        } else {
            vec![
                ("index_translate", "Index-Translate"),
                ("edge_free", "Edge"),
                ("google_free", "Google"),
                ("openai_compatible", "AI LLM"),
                ("claude", "Claude"),
                ("deepl", "DeepL"),
            ]
            .into_iter()
            .map(|(id, lbl)| {
                let checked = compare_engines.iter().any(|c| c == id);
                (id.to_string(), lbl.to_string(), checked)
            })
            .collect()
        };

        card.child(flat_divider(pal)).child(
            v_flex()
                .w_full()
                .min_w_0()
                .gap(px(7.0))
                .child(
                    h_dir()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_secondary)
                                .child(i18n::t_or(
                                    "",
                                    "独立翻译窗口 · 多引擎并行对照（最多 4 家）",
                                    "Translator Window · Parallel Compare Engines (up to 4)",
                                )),
                        )
                        .child(micro_tag(
                            format!("{}/{MAX_COMPARE_ENGINES}", compare_engines.len().min(MAX_COMPARE_ENGINES)),
                            false,
                            pal,
                        )),
                )
                .child(
                    h_dir()
                        .w_full()
                        .flex_wrap()
                        .gap(px(6.0))
                        .children(compare_options.into_iter().map(|(cid, lbl, checked)| {
                            let cur_sel = compare_engines.clone();
                            let cid_click = cid.clone();
                            selectable_chip(
                                SharedString::from(format!("tr-cmp-prof-{cid}")),
                                lbl,
                                checked,
                                pal,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                match toggle_profile_compare_selection(&cur_sel, &cid_click) {
                                    Ok(next) => {
                                        let dom = this
                                            .domains
                                            .entry("translate".to_string())
                                            .or_insert_with(|| json!({}));
                                        write_dotted_value(dom, "compareEngines", json!(next));
                                        this.invoke_host_action_and_refresh(
                                            "translate.updateSettings",
                                            json!({ "compareEngines": next }),
                                            i18n::t_or_str(
                                                "",
                                                "已更新多引擎并行对照列表",
                                                "Updated parallel compare engines",
                                            ),
                                            "ocr",
                                            cx,
                                        );
                                    }
                                    Err("min_one") => {
                                        this.toast_text = Some((
                                            i18n::t_or_str(
                                                "",
                                                "至少保留 1 个并行对照引擎",
                                                "Keep at least 1 compare engine selected",
                                            ),
                                            true,
                                        ));
                                        cx.notify();
                                    }
                                    Err("max_four") => {
                                        this.toast_text = Some((
                                            i18n::t_or_str(
                                                "",
                                                "最多同时并行对照 4 家翻译引擎",
                                                "Select at most 4 engines for parallel comparison",
                                            ),
                                            true,
                                        ));
                                        cx.notify();
                                    }
                                    Err(_) => {}
                                }
                            }))
                        })),
                ),
        )
    }

    /// 渲染页内「+ 添加翻译服务」分组面板（按 16 语种智能排序 + 实时关键词筛选）
    #[allow(clippy::too_many_arguments)]
    fn render_translate_add_picker(
        &mut self,
        locale: &str,
        existing_profiles: &[TranslateProfileItem],
        active_profile_id: &str,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let search_inp = self.get_or_create_input(
            "tr-add-picker-search",
            &i18n::t_or_str(
                "",
                "搜索服务名、厂商或协议（如 硅基流动 / DeepSeek / 百度 / Azure / Ollama）...",
                "Search provider, vendor, or protocol (e.g. OpenAI / DeepL / Azure / Ollama)...",
            ),
            window,
            cx,
        );
        let query = search_inp.read(cx).value().trim().to_string();
        let groups = grouped_service_catalog_for_locale(locale, &query);
        let existing_ids: Vec<String> = existing_profiles.iter().map(|p| p.id.clone()).collect();
        let zh_cn = is_zh_cn_locale(locale);

        let mut panel = v_flex()
            .w_full()
            .min_w_0()
            .p(px(14.0))
            .rounded(px(R_CARD))
            .bg(pal.surface_bg)
            .border_1()
            .border_color(pal.accent_border)
            .gap(px(12.0))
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
                            .min_w(px(220.0))
                            .child(Input::new(&search_inp).cleanable(true)),
                    )
                    .child(
                        std_button(
                            "tr-add-picker-close",
                            i18n::t_or("", "关闭 (Esc)", "Close (Esc)"),
                            BTN_H_COMPACT,
                        )
                        .ghost()
                        .icon(t3k_btn_icon("x"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.ui_flags.insert("tr_add_picker_open".into(), false);
                            cx.notify();
                        })),
                    ),
            );

        if groups.is_empty() {
            panel = panel.child(
                div()
                    .py(px(14.0))
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_muted)
                    .child(i18n::t_or(
                        "",
                        "未找到匹配的翻译服务，请尝试更短的关键词",
                        "No matching services found. Try a shorter keyword.",
                    )),
            );
        } else {
            for (g_zh, g_en, specs) in groups {
                panel = panel.child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap(px(7.0))
                        .child(
                            h_dir()
                                .gap(px(6.0))
                                .items_center()
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_secondary)
                                        .child(i18n::t_or("", g_zh, g_en)),
                                )
                                .child(micro_tag(specs.len().to_string(), false, pal)),
                        )
                        .child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .flex_wrap()
                                .gap(px(8.0))
                                .children(specs.into_iter().map(|spec| {
                                    let existing_clone = existing_profiles.to_vec();
                                    let existing_ids_clone = existing_ids.clone();
                                    let active_clone = active_profile_id.to_string();
                                    let title = i18n::t_or_str("", spec.display_name_zh, spec.display_name_en);
                                    let badge = if spec.catalog_id == "index_translate" && !zh_cn {
                                        i18n::t_or_str("", "中文/亚太优化", "CN/APAC Tuned")
                                    } else {
                                        i18n::t_or_str("", spec.badge_zh, spec.badge_en)
                                    };
                                    let desc = i18n::t_or_str("", spec.desc_zh, spec.desc_en);
                                    let title_toast = title.clone();
                                    let at_limit = existing_profiles.len() >= MAX_TRANSLATE_PROFILES;

                                    v_flex()
                                        .id(SharedString::from(format!("tr-cat-{}", spec.catalog_id)))
                                        .when(is_narrow, |d| d.w_full())
                                        .when(!is_narrow, |d| d.w(px(230.0)))
                                        .min_w_0()
                                        .p(px(10.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.surface_elevated)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .cursor_pointer()
                                        .hover(move |s| s.bg(pal.wash).border_color(pal.accent_border))
                                        .gap(px(4.0))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            if at_limit {
                                                this.toast_text = Some((
                                                    i18n::t_or_str(
                                                        "",
                                                        "已达到最多 32 个翻译服务槽位上限",
                                                        "Maximum of 32 translation profiles reached",
                                                    ),
                                                    true,
                                                ));
                                                cx.notify();
                                                return;
                                            }
                                            let new_id = generate_next_profile_id(
                                                spec.catalog_id,
                                                &existing_ids_clone,
                                            );
                                            let next_prio = existing_clone
                                                .iter()
                                                .map(|p| p.priority)
                                                .max()
                                                .unwrap_or(-1)
                                                + 1;
                                            let new_prof = TranslateProfileItem {
                                                id: new_id.clone(),
                                                kind: spec.kind.to_string(),
                                                display_name: title_toast.clone(),
                                                base_url: spec.base_url.to_string(),
                                                model: spec.model.to_string(),
                                                region: spec.region.to_string(),
                                                enabled: true,
                                                priority: next_prio,
                                                has_api_key: false,
                                                api_key_masked: String::new(),
                                                has_app_id: false,
                                                app_id_masked: String::new(),
                                            };
                                            let mut next_profs = existing_clone.clone();
                                            next_profs.push(new_prof);
                                            let write_arr = build_profiles_write_payload(
                                                &next_profs,
                                                "",
                                                None,
                                                false,
                                                None,
                                                false,
                                            );
                                            let next_active = if active_clone.is_empty() {
                                                new_id.clone()
                                            } else {
                                                active_clone.clone()
                                            };
                                            this.ui_flags.insert("tr_add_picker_open".into(), false);
                                            this.ui_strings
                                                .insert("tr_editing_profile_id".into(), new_id.clone());
                                            let dom = this
                                                .domains
                                                .entry("translate".to_string())
                                                .or_insert_with(|| json!({}));
                                            write_dotted_value(dom, "profiles", write_arr.clone());
                                            if active_clone.is_empty() {
                                                write_dotted_value(
                                                    dom,
                                                    "activeProfileId",
                                                    json!(next_active),
                                                );
                                            }
                                            let added_label = title_toast.clone();
                                            this.call_rpc_media_cb(
                                                "translate.updateSettings",
                                                json!({
                                                    "profiles": write_arr,
                                                    "activeProfileId": next_active,
                                                }),
                                                6000,
                                                window,
                                                cx,
                                                move |view, resp, _, _| {
                                                    let ok = resp
                                                        .get("success")
                                                        .and_then(Value::as_bool)
                                                        .unwrap_or(true);
                                                    if !ok {
                                                        let err = resp
                                                            .get("error")
                                                            .and_then(Value::as_str)
                                                            .map(friendly_backend_error)
                                                            .unwrap_or_else(|| {
                                                                i18n::t_or_str(
                                                                    "",
                                                                    "创建翻译服务失败",
                                                                    "Failed to create service profile",
                                                                )
                                                            });
                                                        view.toast_text = Some((err, true));
                                                        return;
                                                    }
                                                    if let Some(s) = resp.get("settings") {
                                                        view.domains.insert("translate".into(), s.clone());
                                                    }
                                                    view.toast_text = Some((
                                                        fmt_bilingual(
                                                            "已添加「{{name}}」，请完善下方参数并保存",
                                                            "Added \"{{name}}\". Configure parameters below and save.",
                                                            &[("name", &added_label)],
                                                        ),
                                                        false,
                                                    ));
                                                },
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
                                                        .truncate()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .child(title),
                                                )
                                                .child(micro_tag(badge, !spec.needs_api_key, pal)),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .whitespace_normal()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(desc),
                                        )
                                })),
                        ),
                );
            }
        }

        panel
    }

    /// 渲染单个服务槽位的专属参数编辑表单（所有 InputState 严格按 profile.id 隔离）
    #[allow(clippy::too_many_arguments)]
    fn render_translate_profile_editor(
        &mut self,
        prof: &TranslateProfileItem,
        all_profiles: &[TranslateProfileItem],
        target_lang: &str,
        secondary_lang: &str,
        timeout_sec: i64,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let pid = prof.id.clone();
        let kind = prof.kind.to_ascii_lowercase();
        let k_name = format!("tr-prof-{pid}-name");
        let k_url = format!("tr-prof-{pid}-url");
        let k_model = format!("tr-prof-{pid}-model");
        let k_region = format!("tr-prof-{pid}-region");
        let k_appid = format!("tr-prof-{pid}-appid");
        let k_apikey = format!("tr-prof-{pid}-apikey");

        let name_inp = self.get_or_create_input(
            &k_name,
            &i18n::t_or_str("", "例如：硅基流动-主力", "e.g. OpenAI-Work"),
            window,
            cx,
        );
        let url_ph = match kind.as_str() {
            "deepl" => i18n::t_or_str("", "留空自动识别 Free / Pro", "Leave blank for auto Free/Pro"),
            "niutrans" => DEFAULT_NIUTRANS_BASE_URL.to_string(),
            "baidu" => DEFAULT_BAIDU_BASE_URL.to_string(),
            "tencent_tmt" => DEFAULT_TENCENT_TMT_BASE_URL.to_string(),
            "volc_translate" => DEFAULT_VOLC_TRANSLATE_BASE_URL.to_string(),
            "azure_translator" => DEFAULT_AZURE_TRANSLATOR_BASE_URL.to_string(),
            "claude" => DEFAULT_CLAUDE_BASE_URL.to_string(),
            _ => "https://api.openai.com/v1".to_string(),
        };
        let url_inp = self.get_or_create_input(&k_url, &url_ph, window, cx);
        let model_inp = self.get_or_create_input(
            &k_model,
            if kind == "claude" { DEFAULT_CLAUDE_MODEL } else { "gpt-4o-mini" },
            window,
            cx,
        );
        let region_ph = match kind.as_str() {
            "tencent_tmt" => DEFAULT_TENCENT_TMT_REGION,
            "volc_translate" => DEFAULT_VOLC_TRANSLATE_REGION,
            _ => "eastus / global",
        };
        let region_inp = self.get_or_create_input(&k_region, region_ph, window, cx);

        let app_id_label = match kind.as_str() {
            "baidu" => i18n::t_or_str("", "百度 App ID（DPAPI 加密）", "Baidu App ID (DPAPI Encrypted)"),
            "tencent_tmt" => i18n::t_or_str("", "腾讯云 SecretId（DPAPI 加密）", "Tencent SecretId (DPAPI Encrypted)"),
            "volc_translate" => i18n::t_or_str("", "火山 AccessKey / AK（DPAPI 加密）", "Volcengine AccessKey / AK (DPAPI Encrypted)"),
            _ => i18n::t_or_str("", "App ID（DPAPI 加密）", "App ID (DPAPI Encrypted)"),
        };
        let api_key_label = match kind.as_str() {
            "baidu" => i18n::t_or_str("", "百度 Secret Key（DPAPI 加密）", "Baidu Secret Key (DPAPI Encrypted)"),
            "tencent_tmt" => i18n::t_or_str("", "腾讯云 SecretKey（DPAPI 加密）", "Tencent SecretKey (DPAPI Encrypted)"),
            "volc_translate" => i18n::t_or_str("", "火山 SecretKey / SK（DPAPI 加密）", "Volcengine SecretKey / SK (DPAPI Encrypted)"),
            "azure_translator" => i18n::t_or_str("", "Azure Subscription Key（DPAPI 加密）", "Azure Subscription Key (DPAPI Encrypted)"),
            "niutrans" => i18n::t_or_str("", "小牛翻译 API Key（DPAPI 加密）", "NiuTrans API Key (DPAPI Encrypted)"),
            "deepl" => i18n::t_or_str("", "DeepL Auth Key（DPAPI 加密）", "DeepL Auth Key (DPAPI Encrypted)"),
            "claude" => i18n::t_or_str("", "Claude API Key（DPAPI 加密）", "Claude API Key (DPAPI Encrypted)"),
            _ => i18n::t_or_str("", "API Key（DPAPI 加密，本地模型留空）", "API Key (DPAPI Encrypted, blank for local)"),
        };

        let appid_ph = if prof.has_app_id {
            i18n::t_or_str("", "留空保持已保存凭据不变，或输入新值覆盖", "Leave blank to keep saved value, or enter new")
        } else {
            i18n::t_or_str("", "输入 App ID / SecretId / AccessKey", "Enter App ID / SecretId / AccessKey")
        };
        let apikey_ph = if prof.has_api_key {
            i18n::t_or_str("", "留空保持已保存密钥不变，或粘贴新 Key 覆盖", "Leave blank to keep saved key, or paste new key")
        } else {
            i18n::t_or_str("", "输入 API Key / SecretKey", "Enter API Key / SecretKey")
        };

        let appid_inp = self.get_or_create_secret_input(&k_appid, &appid_ph, window, cx);
        let apikey_inp = self.get_or_create_secret_input(&k_apikey, &apikey_ph, window, cx);

        // 仅同步元数据字段（绝不将任何掩码或旧密钥填入密码输入框）
        for (key, ent, bval) in [
            (k_name.as_str(), &name_inp, prof.display_name.as_str()),
            (k_url.as_str(), &url_inp, prof.base_url.as_str()),
            (k_model.as_str(), &model_inp, prof.model.as_str()),
            (k_region.as_str(), &region_inp, prof.region.as_str()),
        ] {
            let prev = self
                .text_input_last_backend
                .get(key)
                .map(String::as_str)
                .unwrap_or("");
            if prev != bval {
                let ui_now = ent.read(cx).value().to_string();
                if ui_now == prev || ui_now.is_empty() {
                    let nv = bval.to_string();
                    ent.update(cx, |s, cx| s.set_value(nv, window, cx));
                }
                self.text_input_last_backend
                    .insert(key.to_string(), bval.to_string());
            }
        }

        let spec_opt = catalog_spec_for_profile(prof);
        let needs_model = matches!(kind.as_str(), "openai_compatible" | "claude");
        let needs_url = !matches!(kind.as_str(), "edge_free" | "google_free" | "index_translate");
        let needs_api_key = spec_opt
            .map(|s| s.needs_api_key || s.catalog_id == "ollama" || s.catalog_id == "lm_studio")
            .unwrap_or(!matches!(kind.as_str(), "edge_free" | "google_free" | "index_translate"))
            && !matches!(kind.as_str(), "edge_free" | "google_free" | "index_translate");
        let needs_app_id = spec_opt
            .map(|s| s.needs_app_id)
            .unwrap_or_else(|| matches!(kind.as_str(), "baidu" | "tencent_tmt" | "volc_translate"));
        let needs_region = spec_opt
            .map(|s| s.uses_region)
            .unwrap_or_else(|| matches!(kind.as_str(), "tencent_tmt" | "volc_translate" | "azure_translator"));

        let mut form = v_flex()
            .w_full()
            .min_w_0()
            .p(px(12.0))
            .rounded(px(R_CONTROL))
            .bg(pal.surface_bg)
            .border_1()
            .border_color(pal.border_hairline)
            .gap(px(9.0))
            // 展示名称
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_secondary)
                            .child(i18n::t_or("", "服务显示名称（可区分多账号）", "Display Name")),
                    )
                    .child(Input::new(&name_inp).cleanable(true)),
            );

        // 免 Key Index-Translate 3 档模型切换
        if kind == "index_translate" {
            let model_for_idx = model_inp.clone();
            let cur_m = model_inp.read(cx).value().trim().to_string();
            form = form.child(
                v_flex()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_secondary)
                            .child(i18n::t_or("", "选择免费 AI 模型档位", "Select Free AI Model Tier")),
                    )
                    .child(
                        h_dir()
                            .gap(px(6.0))
                            .flex_wrap()
                            .children(INDEX_TRANSLATE_MODELS.iter().map(|&(mid, lbl, _)| {
                                let m_c = model_for_idx.clone();
                                selectable_chip(
                                    SharedString::from(format!("tr-prof-idx-{pid}-{mid}")),
                                    i18n::tr_zh_str(lbl),
                                    cur_m.eq_ignore_ascii_case(mid),
                                    pal,
                                )
                                .on_click(cx.listener(move |_, _, window, cx| {
                                    m_c.update(cx, |s, cx| s.set_value(mid, window, cx));
                                }))
                            })),
                    ),
            );
        }

        if matches!(kind.as_str(), "edge_free" | "google_free") {
            form = form.child(
                div()
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_muted)
                    .child(i18n::t_or(
                        "",
                        "免 Key 公共通道开箱即用，无需填写密钥或接口地址。",
                        "Keyless public channel works out of the box with no credentials required.",
                    )),
            );
        }

        // URL / 模型 / 区域字段
        if needs_url || needs_model || needs_region {
            let mut row = div()
                .w_full()
                .min_w_0()
                .flex()
                .when(is_narrow, |d| d.flex_col())
                .when(!is_narrow, |d| d.flex_row_dir())
                .gap(px(10.0));
            if needs_url {
                row = row.child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_secondary)
                                .child(i18n::t_or("", "接口地址 (Endpoint / Base URL，可选留空走默认)", "Endpoint / Base URL (blank for default)")),
                        )
                        .child(Input::new(&url_inp).cleanable(true)),
                );
            }
            if needs_model {
                row = row.child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_secondary)
                                .child(i18n::t_or("", "模型名称", "Model")),
                        )
                        .child(Input::new(&model_inp).cleanable(true)),
                );
            }
            if needs_region {
                let reg_lbl = if kind == "azure_translator" {
                    i18n::t_or_str("", "区域 Region（可选，多区域资源必填）", "Region (optional; required for regional resources)")
                } else {
                    i18n::t_or_str("", "区域 Region", "Region")
                };
                row = row.child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_secondary)
                                .child(reg_lbl),
                        )
                        .child(Input::new(&region_inp).cleanable(true)),
                );
            }
            form = form.child(row);
        }

        // AppID / SecretId / AccessKey 字段
        if needs_app_id {
            let pid_clr_app = pid.clone();
            let all_clr_app = all_profiles.to_vec();
            let appid_clr_inp = appid_inp.clone();
            form = form.child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(px(4.0))
                    .child(
                        h_dir()
                            .gap(px(7.0))
                            .items_center()
                            .flex_wrap()
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(app_id_label),
                            )
                            .when(prof.has_app_id, |r| {
                                r.child(
                                    h_dir()
                                        .gap(px(4.0))
                                        .items_center()
                                        .child(lucide_svg("shield", 12.0).text_color(pal.success))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.success)
                                                .child(i18n::tr_zh_str("已安全存储")),
                                        )
                                        .when(!prof.app_id_masked.is_empty(), |rr| {
                                            rr.child(inline_code_pill(prof.app_id_masked.clone(), pal))
                                        }),
                                )
                            }),
                    )
                    .child(
                        h_dir()
                            .w_full()
                            .gap(px(8.0))
                            .items_center()
                            .child(div().flex_1().min_w_0().child(Input::new(&appid_inp).mask_toggle().cleanable(true)))
                            .when(prof.has_app_id, |r| {
                                r.child(
                                    std_button(
                                        SharedString::from(format!("tr-prof-clr-app-{pid}")),
                                        i18n::t_or("", "清除 ID", "Clear ID"),
                                        BTN_H_STANDARD,
                                    )
                                    .outline()
                                    .flex_shrink_0()
                                    .icon(t3k_btn_icon("trash-2"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        appid_clr_inp.update(cx, |s, cx| s.set_value("", window, cx));
                                        let write_arr = build_profiles_write_payload(
                                            &all_clr_app,
                                            &pid_clr_app,
                                            None,
                                            false,
                                            None,
                                            true,
                                        );
                                        this.invoke_host_action_and_refresh(
                                            "translate.updateSettings",
                                            json!({ "profiles": write_arr }),
                                            i18n::t_or_str("", "已清除该服务的 App ID / SecretId / AK", "Cleared saved App ID / SecretId / AK"),
                                            "ocr",
                                            cx,
                                        );
                                    })),
                                )
                            }),
                    ),
            );
        }

        // API Key / SecretKey 字段
        if needs_api_key {
            let pid_clr_key = pid.clone();
            let all_clr_key = all_profiles.to_vec();
            let apikey_clr_inp = apikey_inp.clone();
            form = form.child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(px(4.0))
                    .child(
                        h_dir()
                            .gap(px(7.0))
                            .items_center()
                            .flex_wrap()
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(api_key_label),
                            )
                            .when(prof.has_api_key, |r| {
                                r.child(
                                    h_dir()
                                        .gap(px(4.0))
                                        .items_center()
                                        .child(lucide_svg("shield", 12.0).text_color(pal.success))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.success)
                                                .child(i18n::tr_zh_str("已安全存储")),
                                        )
                                        .when(!prof.api_key_masked.is_empty(), |rr| {
                                            rr.child(inline_code_pill(prof.api_key_masked.clone(), pal))
                                        }),
                                )
                            }),
                    )
                    .child(
                        h_dir()
                            .w_full()
                            .gap(px(8.0))
                            .items_center()
                            .child(div().flex_1().min_w_0().child(Input::new(&apikey_inp).mask_toggle().cleanable(true)))
                            .when(prof.has_api_key, |r| {
                                r.child(
                                    std_button(
                                        SharedString::from(format!("tr-prof-clr-key-{pid}")),
                                        i18n::tr_zh_str("清除密钥"),
                                        BTN_H_STANDARD,
                                    )
                                    .outline()
                                    .flex_shrink_0()
                                    .icon(t3k_btn_icon("trash-2"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        apikey_clr_inp.update(cx, |s, cx| s.set_value("", window, cx));
                                        let write_arr = build_profiles_write_payload(
                                            &all_clr_key,
                                            &pid_clr_key,
                                            None,
                                            true,
                                            None,
                                            false,
                                        );
                                        this.invoke_host_action_and_refresh(
                                            "translate.updateSettings",
                                            json!({ "profiles": write_arr }),
                                            i18n::t_or_str("", "已清除该服务的 API Key / SecretKey", "Cleared saved API Key / SecretKey"),
                                            "ocr",
                                            cx,
                                        );
                                    })),
                                )
                            }),
                    ),
            );
        }

        // 保存与临时草稿测速按钮
        let n_save = name_inp.clone();
        let u_save = url_inp.clone();
        let m_save = model_inp.clone();
        let r_save = region_inp.clone();
        let a_save = appid_inp.clone();
        let k_save = apikey_inp.clone();
        let pid_save = pid.clone();
        let all_save = all_profiles.to_vec();

        let n_test = name_inp;
        let u_test = url_inp;
        let m_test = model_inp;
        let r_test = region_inp;
        let a_test = appid_inp;
        let k_test = apikey_inp;
        let pid_test = pid.clone();
        let kind_test = prof.kind.clone();
        let target_test = target_lang.to_string();
        let secondary_test = secondary_lang.to_string();
        let test_flag_key = format!("tr_prof_testing:{pid}");
        let is_testing = self.ui_flags.get(&test_flag_key).copied().unwrap_or(false);

        form.child(
            h_dir()
                .pt(px(2.0))
                .gap(px(8.0))
                .flex_wrap()
                .items_center()
                .child(
                    std_button(
                        SharedString::from(format!("tr-prof-save-{pid}")),
                        i18n::t_or("", "保存此服务配置", "Save Service Profile"),
                        BTN_H_STANDARD,
                    )
                    .primary()
                    .icon(t3k_btn_icon("check"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let new_name = n_save.read(cx).value().trim().to_string();
                        let new_url = u_save.read(cx).value().trim().to_string();
                        let new_model = m_save.read(cx).value().trim().to_string();
                        let new_region = r_save.read(cx).value().trim().to_string();
                        let new_app = a_save.read(cx).value().trim().to_string();
                        let new_key = k_save.read(cx).value().trim().to_string();

                        let mut next_profs = all_save.clone();
                        for p in &mut next_profs {
                            if p.id == pid_save {
                                if !new_name.is_empty() {
                                    p.display_name = new_name.clone();
                                }
                                p.base_url = new_url.clone();
                                p.model = new_model.clone();
                                p.region = new_region.clone();
                            }
                        }
                        let write_arr = build_profiles_write_payload(
                            &next_profs,
                            &pid_save,
                            if new_key.is_empty() { None } else { Some(&new_key) },
                            false,
                            if new_app.is_empty() { None } else { Some(&new_app) },
                            false,
                        );
                        let a_clr = a_save.clone();
                        let k_clr = k_save.clone();
                        this.call_rpc_media_cb(
                            "translate.updateSettings",
                            json!({ "profiles": write_arr }),
                            6000,
                            window,
                            cx,
                            move |view, resp, window, cx| {
                                let ok = resp
                                    .get("success")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(true);
                                if !ok {
                                    let err = resp
                                        .get("error")
                                        .and_then(Value::as_str)
                                        .map(friendly_backend_error)
                                        .unwrap_or_else(|| {
                                            i18n::t_or_str("", "保存服务配置失败", "Failed to save service profile")
                                        });
                                    view.toast_text = Some((err, true));
                                    return;
                                }
                                if let Some(s) = resp.get("settings") {
                                    view.domains.insert("translate".into(), s.clone());
                                }
                                // 保存成功后立即清空内存中的明文秘钥输入框，绝不残留
                                a_clr.update(cx, |s, cx| s.set_value("", window, cx));
                                k_clr.update(cx, |s, cx| s.set_value("", window, cx));
                                view.toast_text = Some((
                                    i18n::t_or_str("", "已保存翻译服务配置与加密凭据", "Saved service profile and encrypted credentials"),
                                    false,
                                ));
                                view.fetch_domain_for_page("ocr", cx);
                            },
                        );
                    })),
                )
                .child(
                    std_button(
                        SharedString::from(format!("tr-prof-draft-test-{pid}")),
                        if is_testing {
                            i18n::t_or("", "测速中...", "Testing...")
                        } else {
                            i18n::t_or("", "测试当前草稿", "Test Draft")
                        },
                        BTN_H_STANDARD,
                    )
                    .outline()
                    .disabled(is_testing)
                    .icon(t3k_btn_icon("zap"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let tf = format!("tr_prof_testing:{pid_test}");
                        let tr_k = format!("tr_prof_test_res:{pid_test}");
                        let mut cand_prof = json!({
                            "id": pid_test,
                            "kind": kind_test,
                            "displayName": n_test.read(cx).value().trim().to_string(),
                            "baseUrl": u_test.read(cx).value().trim().to_string(),
                            "model": m_test.read(cx).value().trim().to_string(),
                            "region": r_test.read(cx).value().trim().to_string(),
                        });
                        let k_val = k_test.read(cx).value().trim().to_string();
                        let a_val = a_test.read(cx).value().trim().to_string();
                        if let Some(obj) = cand_prof.as_object_mut() {
                            if !k_val.is_empty() {
                                obj.insert("apiKey".into(), json!(k_val));
                            }
                            if !a_val.is_empty() {
                                obj.insert("appId".into(), json!(a_val));
                            }
                        }
                        this.ui_flags.insert(tf.clone(), true);
                        this.ui_values.remove(&tr_k);
                        cx.notify();
                        this.call_rpc_media_cb(
                            "translate.testConnection",
                            json!({
                                "profileId": pid_test,
                                "profile": cand_prof,
                                "targetLang": target_test,
                                "secondaryTargetLang": secondary_test,
                                "timeoutSec": timeout_sec,
                            }),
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
                                            "草稿探测通过，耗时 {{ms}} ms",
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
                                        .unwrap_or_else(|| i18n::tr_zh_str("翻译连通性测试失败"));
                                    view.toast_text = Some((err, true));
                                }
                            },
                        );
                    })),
                ),
        )
    }

}
