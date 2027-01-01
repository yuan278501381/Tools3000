// ─────────────────────────────────────────────────────────────────────────────
// settings_media/ocr_recognize.rs — OCR 文字识别健康态与自定义视觉大模型卡片
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

/// 将自定义多模态识图超时毫秒数夹紧至后端合法边界 (3000..=60000 ms)
pub(super) fn clamp_custom_vlm_timeout_ms(raw_ms: i64) -> i64 {
    raw_ms.clamp(3_000, 60_000)
}

/// 构造 `ocr.updateSettings` 的自定义多模态识图增量载荷（严格对齐后端字段；仅当用户输入新 API Key 时写入 `customVlmApiKey`）
pub(super) fn build_ocr_custom_vlm_update_payload(
    enabled: bool,
    reuse_translate_creds: bool,
    base_url: &str,
    new_api_key: &str,
    model: &str,
    fallback_local: bool,
    timeout_ms: i64,
) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert("customVlmEnabled".into(), json!(enabled));
    obj.insert(
        "customVlmReuseTranslateCreds".into(),
        json!(reuse_translate_creds),
    );
    obj.insert("customVlmModel".into(), json!(model.trim()));
    obj.insert("customVlmFallbackLocal".into(), json!(fallback_local));
    obj.insert(
        "customVlmTimeoutMs".into(),
        json!(clamp_custom_vlm_timeout_ms(timeout_ms)),
    );
    if !reuse_translate_creds {
        obj.insert("customVlmBaseUrl".into(), json!(base_url.trim()));
        let trimmed_key = new_api_key.trim();
        if !trimmed_key.is_empty() {
            obj.insert("customVlmApiKey".into(), json!(trimmed_key));
        }
    }
    Value::Object(obj)
}

/// 构造 `ocr.testCustomVlm` 的联机测试载荷（严格对齐后端字段名）
pub(super) fn build_ocr_custom_vlm_test_payload(
    reuse_translate_creds: bool,
    base_url: &str,
    new_api_key: &str,
    model: &str,
    timeout_ms: i64,
) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert("reuseTranslateCreds".into(), json!(reuse_translate_creds));
    obj.insert("model".into(), json!(model.trim()));
    obj.insert(
        "timeoutMs".into(),
        json!(clamp_custom_vlm_timeout_ms(timeout_ms)),
    );
    if !reuse_translate_creds {
        obj.insert("baseUrl".into(), json!(base_url.trim()));
        let trimmed_key = new_api_key.trim();
        if !trimmed_key.is_empty() {
            obj.insert("apiKey".into(), json!(trimmed_key));
        }
    }
    Value::Object(obj)
}


impl SettingsAppView {
    // ═══════════════════════════════════════════════════════════════════════════
    // 4. 文本识别与翻译工作台 (ocr) — 3 子页签全真重铸
    // ═══════════════════════════════════════════════════════════════════════════
    pub(in crate::views::settings_view) fn render_ocr_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        match self.active_sub_tab.as_str() {
            "recognize" => v_flex()
                .w_full()
                .min_w_0()
                .gap(px(12.0))
                .child(self.render_feature_toggle_strip(
                    "ocr",
                    i18n::t_or("", "文字识别 (OCR) 独立开关", "OCR Feature Toggle"),
                    i18n::t_or("", "控制区域识字热键与离线文字识别引擎；若受企业策略锁定将呈只读态", "Controls OCR hotkeys and offline text recognition; read-only when locked by enterprise policy."),
                    "scan-text",
                    pal,
                    cx,
                ))
                .child(self.render_ocr_recognize_banner(pal, is_narrow, window, cx))
                .into_any_element(),
            "translate" => self
                .render_ocr_translate_workbench(pal, is_narrow, window, cx)
                .into_any_element(),
            "models" => self
                .render_ocr_models_workbench(pal, is_narrow, window, cx)
                .into_any_element(),
            _ => div().into_any_element(),
        }
    }

    /// OCR Tab 1 (`recognize`): 引擎健康徽章 + 一键下载离线 PP-OCRv6 引导 + Issue #261 自定义多模态识图高定卡片
    fn render_ocr_recognize_banner(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let available = self
            .ocr_status
            .get("available")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let ms = self
            .ocr_status
            .get("modelStatus")
            .unwrap_or(&self.ocr_status);
        let deep_installed = ms.get("installed").and_then(Value::as_bool).unwrap_or(false)
            || self
                .ocr_status
                .get("deepOcrInstalled")
                .and_then(Value::as_bool)
                .unwrap_or(false);
        let downloading = ms
            .get("downloading")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let active_tier = ms
            .get("activeModelTier")
            .or_else(|| ms.get("modelTier"))
            .and_then(Value::as_str)
            .unwrap_or("mobile");
        let ocr_dom = self.domains.get("ocr");
        let engine_cfg = ocr_dom
            .and_then(|v| v.get("engine"))
            .and_then(Value::as_str)
            .unwrap_or("auto");
        let custom_vlm_enabled = ocr_dom
            .and_then(|v| v.get("customVlmEnabled"))
            .or_else(|| self.ocr_status.get("customVlmEnabled"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let custom_vlm_configured = ocr_dom
            .and_then(|v| v.get("customVlmConfigured"))
            .or_else(|| self.ocr_status.get("customVlmConfigured"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let custom_vlm_fallback = ocr_dom
            .and_then(|v| v.get("customVlmFallbackLocal"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let custom_vlm_model = ocr_dom
            .and_then(|v| v.get("customVlmModel"))
            .or_else(|| self.ocr_status.get("customVlmModel"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        let effective_engine = ocr_dom
            .and_then(|v| v.get("effectiveEngine"))
            .or_else(|| self.ocr_status.get("effectiveEngine"))
            .and_then(Value::as_str)
            .unwrap_or(if custom_vlm_enabled && custom_vlm_configured {
                "custom_vlm"
            } else if deep_installed && engine_cfg != "windows" {
                "ppocr_v4"
            } else {
                "windows"
            });
        let using_custom_vlm =
            effective_engine == "custom_vlm" || (custom_vlm_enabled && custom_vlm_configured);

        let installed_packs = ms
            .get("scriptPacks")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter(|p| p.get("installed").and_then(Value::as_bool).unwrap_or(false))
                    .count()
            })
            .unwrap_or(0);

        let using_ppocr = !using_custom_vlm && deep_installed && engine_cfg != "windows";
        let effective_label = if using_custom_vlm {
            if custom_vlm_model.is_empty() {
                i18n::t_or_str(
                    "ocr.customVlm.effectiveUnnamed",
                    "当前生效：自定义多模态识图模型",
                    "Active: Custom Multimodal Vision OCR",
                )
            } else {
                tools3000_settings_model::i18n::format_interpolated(
                    &i18n::t_or_str(
                        "ocr.customVlm.effectiveNamed",
                        "当前生效：自定义多模态识图 ({{model}})",
                        "Active: Custom Vision OCR ({{model}})",
                    ),
                    &[("model", custom_vlm_model.as_str())],
                    crate::i18n::is_rtl(),
                )
            }
        } else if using_ppocr {
            if active_tier == "server" {
                i18n::tr_zh_str("当前生效：PP-OCRv6 离线精修 (Server)")
            } else {
                i18n::tr_zh_str("当前生效：PP-OCRv6 离线高精度 (Mobile)")
            }
        } else {
            i18n::tr_zh_str("当前生效：Windows 系统内置 OCR")
        };

        let capability_tags = if using_custom_vlm {
            [
                i18n::t_or_str(
                    "ocr.customVlm.capOpenAi",
                    "OpenAI 兼容视觉接口",
                    "OpenAI-Compatible Vision API",
                ),
                i18n::t_or_str(
                    "ocr.customVlm.capComplex",
                    "手写公式与复杂排版",
                    "Handwriting, Formulas & Complex Layouts",
                ),
                if custom_vlm_fallback {
                    i18n::t_or_str(
                        "ocr.customVlm.capFallbackOn",
                        "本地 OCR 自动后备",
                        "Auto Local OCR Fallback",
                    )
                } else {
                    i18n::t_or_str(
                        "ocr.customVlm.capCloudOnly",
                        "仅自定义端点识图",
                        "Custom Endpoint Only",
                    )
                },
            ]
        } else if using_ppocr {
            [
                i18n::tr_zh_str("50+ 语言混排"),
                i18n::tr_zh_str("代码与复杂表格"),
                i18n::tr_zh_str("100% 本地零上传"),
            ]
        } else {
            [
                i18n::tr_zh_str("零额外体积"),
                i18n::tr_zh_str("系统原生离线"),
                i18n::tr_zh_str("可升级 PP-OCRv6 精修"),
            ]
        };

        let safe_cpu_banner = self.render_ocr_safe_cpu_banner("rec", ms, pal, cx);
        let custom_vlm_card = self.render_ocr_custom_vlm_card(pal, is_narrow, window, cx);

        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(12.0))
            .when_some(safe_cpu_banner, |col, b| col.child(b))
            .child(
                gradient_hero_card(pal)
                    .p(px(18.0))
                    .gap(px(12.0))
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(14.0))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w(px(260.0))
                                    .gap(px(13.0))
                                    .items_start()
                                    .child(
                                        div()
                                            .size(px(42.0))
                                            .flex_shrink_0()
                                            .rounded(px(11.0))
                                            .bg(pal.accent_soft)
                                            .border_1()
                                            .border_color(pal.accent_border)
                                            .shadow(pill_shadows(pal.dark))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(lucide_svg("scan-text", 20.0).text_color(pal.accent_text)),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(5.0))
                                            .child(
                                                h_dir()
                                                    .gap(px(8.0))
                                                    .items_center()
                                                    .flex_wrap()
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(pal.text_primary)
                                                            .child(effective_label),
                                                    )
                                                    .child(status_pill(
                                                        if available || using_custom_vlm {
                                                            pal.success
                                                        } else {
                                                            pal.warning
                                                        },
                                                        if available || using_custom_vlm {
                                                            i18n::tr_zh_str("引擎就绪")
                                                        } else {
                                                            i18n::tr_zh_str("引擎不可用")
                                                        },
                                                        pal,
                                                    ))
                                                    .when(using_custom_vlm, |r| {
                                                        let lbl = if custom_vlm_model.is_empty() {
                                                            i18n::t_or_str(
                                                                "ocr.customVlm.badgeActive",
                                                                "自定义多模态识图已启用",
                                                                "Custom VLM OCR Active",
                                                            )
                                                        } else {
                                                            format!("VLM · {}", ltr_isolate(&custom_vlm_model))
                                                        };
                                                        r.child(status_pill(pal.accent, lbl, pal))
                                                    })
                                                    .when(custom_vlm_enabled && !custom_vlm_configured, |r| {
                                                        r.child(status_pill(
                                                            pal.warning,
                                                            i18n::t_or_str(
                                                                "ocr.customVlm.badgeIncomplete",
                                                                "多模态待完善配置",
                                                                "VLM Setup Incomplete",
                                                            ),
                                                            pal,
                                                        ))
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .line_height(crate::typography::spx(18.0))
                                                    .text_color(pal.text_secondary)
                                                    .child(if using_custom_vlm {
                                                        if custom_vlm_fallback {
                                                            i18n::t_or_str(
                                                                "ocr.customVlm.heroDescFallback",
                                                                "截屏识字与截图翻译将优先调用下方自定义多模态视觉接口；网络异常或超时会自动无缝回退本地 OCR",
                                                                "Screen OCR and screenshot translation prioritize your custom multimodal endpoint, seamlessly falling back to local OCR on errors or timeout",
                                                            )
                                                        } else {
                                                            i18n::t_or_str(
                                                                "ocr.customVlm.heroDescStrict",
                                                                "截屏识字与截图翻译将调用下方自定义多模态视觉接口（当前已关闭本地 OCR 自动后备）",
                                                                "Screen OCR and screenshot translation use your custom multimodal endpoint (local OCR fallback is currently off)",
                                                            )
                                                        }
                                                    } else if deep_installed {
                                                        i18n::tr_zh_fmt_str("本地离线 PP-OCRv6 已就绪（50 种常见语言 + 已装 {{installed_packs}}/4 个小语种扩展包），全程本地推理零隐私外传", &[("installed_packs", &format!("{}", installed_packs))])
                                                    } else {
                                                        i18n::tr_zh_str("下载 ~30 MB 离线 PP-OCRv6 模型，显著提升照片、海报、复杂表格与小字代码识别精度")
                                                    }),
                                            )
                                            .child(
                                                h_dir()
                                                    .pt(px(2.0))
                                                    .gap(px(6.0))
                                                    .flex_wrap()
                                                    .children(capability_tags.into_iter().map(|tag| {
                                                        div()
                                                            .px(px(8.0))
                                                            .py(px(2.0))
                                                            .rounded(px(99.0))
                                                            .bg(pal.surface_bg)
                                                            .border_1()
                                                            .border_color(pal.border_hairline)
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child(tag)
                                                    })),
                                            ),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(
                                        std_button("ocr-rec-try-now", i18n::tr_zh_str("立即截屏识字"), BTN_H_STANDARD)
                                            .outline()
                                            .icon(t3k_btn_icon("scan-text"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "capture.startOcr",
                                                    json!({}),
                                                    i18n::tr_zh_str("已启动截屏文字识别"),
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(if !deep_installed {
                                        std_button(
                                            "ocr-rec-dl-v6",
                                            if downloading {
                                                i18n::tr_zh_str("正在下载 PP-OCRv6...")
                                            } else {
                                                i18n::tr_zh_str("下载离线 PP-OCRv6 (~30 MB)")
                                            },
                                            BTN_H_STANDARD,
                                        )
                                        .primary()
                                        .icon(t3k_btn_icon("download"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.cancel_hotkey_recording(cx);
                                            this.active_sub_tab = "models".to_string();
                                            let already_dl = this
                                                .ocr_status
                                                .get("modelStatus")
                                                .unwrap_or(&this.ocr_status)
                                                .get("downloading")
                                                .and_then(Value::as_bool)
                                                .unwrap_or(false);
                                            if !already_dl {
                                                this.call_rpc_media_cb(
                                                    "ocr.downloadModel",
                                                    json!({ "tier": "mobile" }),
                                                    5000,
                                                    window,
                                                    cx,
                                                    |view, resp, _, cx| {
                                                        if let Some(ms) = resp.get("modelStatus").cloned()
                                                            && let Some(obj) = view.ocr_status.as_object_mut() {
                                                                obj.insert("modelStatus".into(), ms);
                                                            }
                                                        view.toast_text = Some((
                                                            i18n::tr_zh_str("已启动 PP-OCRv6 离线模型下载"),
                                                            false,
                                                        ));
                                                        view.ensure_ocr_model_poll_running(cx);
                                                    },
                                                );
                                            } else {
                                                this.ensure_ocr_model_poll_running(cx);
                                            }
                                            cx.notify();
                                        }))
                                        .into_any_element()
                                    } else {
                                        std_button("ocr-rec-goto-models", i18n::tr_zh_str("模型与语种包"), BTN_H_STANDARD)
                                            .outline()
                                            .icon(t3k_btn_icon("sliders-horizontal"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.cancel_hotkey_recording(cx);
                                                this.active_sub_tab = "models".to_string();
                                                cx.notify();
                                            }))
                                            .into_any_element()
                                    }),
                            ),
                    ),
            )
            .child(custom_vlm_card)
    }

    /// Issue #261 (`@xunnv`): OCR「自定义多模态识图模型（OpenAI 兼容）」渐进式披露高定配置卡片
    fn render_ocr_custom_vlm_card(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let ocr_dom = self.domains.get("ocr");
        let enabled = ocr_dom
            .and_then(|v| v.get("customVlmEnabled"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let backend_base_url = ocr_dom
            .and_then(|v| v.get("customVlmBaseUrl"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let backend_model = ocr_dom
            .and_then(|v| v.get("customVlmModel"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let has_api_key = ocr_dom
            .and_then(|v| v.get("hasCustomVlmApiKey"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let api_key_masked = ocr_dom
            .and_then(|v| v.get("customVlmApiKeyMasked"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let fallback_local = ocr_dom
            .and_then(|v| v.get("customVlmFallbackLocal"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let reuse_tr_creds = ocr_dom
            .and_then(|v| v.get("customVlmReuseTranslateCreds"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let timeout_ms = clamp_custom_vlm_timeout_ms(
            ocr_dom
                .and_then(|v| v.get("customVlmTimeoutMs"))
                .and_then(Value::as_i64)
                .unwrap_or(30_000),
        );
        let timeout_sec = (timeout_ms / 1000).clamp(3, 60);
        let configured = ocr_dom
            .and_then(|v| v.get("customVlmConfigured"))
            .or_else(|| self.ocr_status.get("customVlmConfigured"))
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let tr_dom = self.domains.get("translate");
        let tr_oai_url = tr_dom
            .and_then(|v| v.get("openaiBaseUrl"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        let tr_has_oai_key = tr_dom
            .and_then(|v| v.get("hasOpenaiApiKey"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let tr_reusable_custom =
            !tr_oai_url.is_empty() && !is_bilibili_index_url(&tr_oai_url);

        let vlm_testing = *self.ui_flags.get("ocr_vlm_testing").unwrap_or(&false);
        let vlm_test_res = self.ui_values.get("ocr_vlm_test_res").cloned();

        // 仅在卡片展开时惰性创建/同步输入控件，默认关闭态零额外 InputState 内存
        let (url_inp_opt, model_inp_opt, key_inp_opt) = if enabled {
            let url_inp = self.get_or_create_input(
                "ocr-custom-vlm-url",
                "https://api.openai.com/v1",
                window,
                cx,
            );
            let model_ph = i18n::t_or_str(
                "ocr.customVlm.modelPlaceholder",
                "自由填写任意视觉模型名，如 gpt-4o-mini / qwen-vl-max / gemini-2.5-flash",
                "Enter any vision model name, e.g. gpt-4o-mini / qwen-vl-max / gemini-2.5-flash",
            );
            let model_inp =
                self.get_or_create_input("ocr-custom-vlm-model", &model_ph, window, cx);
            let key_ph = if has_api_key {
                i18n::t_or_str(
                    "ocr.customVlm.apiKeyKeepPlaceholder",
                    "留空保持已加密保存的密钥不变，或粘贴新 Key 覆盖",
                    "Leave blank to keep the encrypted key, or paste a new API key",
                )
            } else {
                i18n::t_or_str(
                    "ocr.customVlm.apiKeyPlaceholder",
                    "输入 API Key（本机 Ollama / vLLM 等本地端点可留空）",
                    "Enter API key (optional for local Ollama / vLLM endpoints)",
                )
            };
            let key_inp =
                self.get_or_create_secret_input("ocr-custom-vlm-key", &key_ph, window, cx);

            for (k, ent, bval) in [
                ("ocr-custom-vlm-url", &url_inp, backend_base_url.as_str()),
                ("ocr-custom-vlm-model", &model_inp, backend_model.as_str()),
            ] {
                let prev = self
                    .text_input_last_backend
                    .get(k)
                    .map(String::as_str)
                    .unwrap_or("");
                if prev != bval {
                    let ui_now = ent.read(cx).value().to_string();
                    if ui_now == prev || ui_now.is_empty() {
                        let nv = bval.to_string();
                        ent.update(cx, |s, cx| s.set_value(nv, window, cx));
                    }
                    self.text_input_last_backend
                        .insert(k.to_string(), bval.to_string());
                }
            }
            (Some(url_inp), Some(model_inp), Some(key_inp))
        } else {
            (None, None, None)
        };

        let status_badge = if !enabled {
            status_pill(
                pal.text_muted,
                i18n::t_or_str(
                    "ocr.customVlm.statusOff",
                    "默认关闭 · 纯本地离线",
                    "Off · Local Offline",
                ),
                pal,
            )
        } else if configured {
            status_pill(
                pal.success,
                i18n::t_or_str(
                    "ocr.customVlm.statusActive",
                    "已启用 · 生效中",
                    "Enabled · Active",
                ),
                pal,
            )
        } else {
            status_pill(
                pal.warning,
                i18n::t_or_str(
                    "ocr.customVlm.statusPending",
                    "已开启 · 待补全配置",
                    "Enabled · Needs Setup",
                ),
                pal,
            )
        };

        elevated_card(pal)
            .w_full()
            .min_w_0()
            .p(px(16.0))
            .gap(px(12.0))
            // ── 渐进式披露顶栏：开关 + 身份标题 + 简短副标题 ──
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
                            .gap(px(11.0))
                            .items_start()
                            .child(
                                div()
                                    .size(px(34.0))
                                    .flex_shrink_0()
                                    .rounded(px(9.0))
                                    .bg(if enabled { pal.accent_soft } else { pal.control_track })
                                    .border_1()
                                    .border_color(if enabled {
                                        pal.accent_border
                                    } else {
                                        pal.border_hairline
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(lucide_svg("sparkles", 16.0).text_color(if enabled {
                                        pal.accent_text
                                    } else {
                                        pal.text_secondary
                                    })),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start_dir()
                                    .gap(px(3.0))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .gap(px(8.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::t_or(
                                                        "ocr.customVlm.cardTitle",
                                                        "自定义多模态识图模型（OpenAI 兼容）",
                                                        "Custom Multimodal Vision OCR (OpenAI-Compatible)",
                                                    )),
                                            )
                                            .child(status_badge),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .line_height(crate::typography::spx(crate::typography::LH_CAPTION))
                                            .text_color(pal.text_secondary)
                                            .child(i18n::t_or(
                                                "ocr.customVlm.cardDesc",
                                                "可选接入任意 OpenAI 兼容视觉大模型（GPT-4o / Qwen-VL / Gemini / Ollama 等），强化手写体、数学公式与复杂排版识别。",
                                                "Optionally connect any OpenAI-compatible vision model (GPT-4o, Qwen-VL, Gemini, Ollama, etc.) for enhanced handwriting, formula, and complex layout OCR.",
                                            )),
                                    ),
                            ),
                    )
                    .child(
                        Switch::new("ocr-custom-vlm-enabled-sw")
                            .checked(enabled)
                            .on_change(cx.listener(|this, next, window, cx| {
                                let next_val = *next;
                                let dom = this
                                    .domains
                                    .entry("ocr".to_string())
                                    .or_insert_with(|| json!({}));
                                write_dotted_value(dom, "customVlmEnabled", json!(next_val));
                                this.call_rpc_media_cb(
                                    "ocr.updateSettings",
                                    json!({ "customVlmEnabled": next_val }),
                                    5000,
                                    window,
                                    cx,
                                    move |view, resp, _, cx| {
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
                                                        "ocr.customVlm.saveFailed",
                                                        "保存自定义多模态识图配置失败",
                                                        "Failed to save custom vision OCR settings",
                                                    )
                                                });
                                            view.toast_text = Some((err, true));
                                        } else {
                                            view.toast_text = Some((
                                                if next_val {
                                                    i18n::t_or_str(
                                                        "ocr.customVlm.enabledToast",
                                                        "已开启自定义多模态识图，请确认下方接口与模型配置",
                                                        "Enabled custom multimodal vision OCR; review endpoint and model below",
                                                    )
                                                } else {
                                                    i18n::t_or_str(
                                                        "ocr.customVlm.disabledToast",
                                                        "已关闭自定义多模态识图，恢复 100% 本地离线识字",
                                                        "Disabled custom multimodal vision OCR; restored 100% local offline OCR",
                                                    )
                                                },
                                                false,
                                            ));
                                        }
                                        view.fetch_rpc_into("ocr", "ocr.getSettings", json!({}), cx);
                                        view.fetch_rpc_into("_ocr_status", "ocr.getStatus", json!({}), cx);
                                    },
                                );
                            })),
                    ),
            )
            // ── 展开配置面板（仅 enabled == true 时展示） ──
            .when(enabled, |card| {
                let url_inp = url_inp_opt.expect("url_inp initialized when enabled");
                let model_inp = model_inp_opt.expect("model_inp initialized when enabled");
                let key_inp = key_inp_opt.expect("key_inp initialized when enabled");

                let url_for_save = url_inp.clone();
                let model_for_save = model_inp.clone();
                let key_for_save = key_inp.clone();
                let url_for_test = url_inp.clone();
                let model_for_test = model_inp.clone();
                let key_for_test = key_inp.clone();
                let key_for_clear = key_inp.clone();

                card.child(flat_divider(pal))
                    // 1. 隐私透明提醒条（纯 Lucide 矢量图标，零 Emoji）
                    .child(notice_banner(
                        "shield",
                        pal.accent,
                        i18n::t_or_str(
                            "ocr.customVlm.privacyTitle",
                            "图像传输与隐私说明",
                            "Image Upload & Privacy Notice",
                        ),
                        i18n::t_or_str(
                            "ocr.customVlm.privacyDesc",
                            "启用后，截屏识字与截图翻译会将您选中的图像区域发送至下方配置的接口地址；关闭上方开关即立即恢复 100% 本地离线识图。",
                            "When enabled, selected capture regions are sent to your configured endpoint for OCR and screenshot translation. Turn the switch off at any time to return to 100% local offline OCR.",
                        ),
                        pal,
                    ))
                    // 2. 凭据模式：复用 AI 翻译凭据开关 + 独立凭据表单
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .p(px(12.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .gap(px(10.0))
                            .child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(10.0))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w(px(200.0))
                                            .items_start_dir()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::t_or(
                                                        "ocr.customVlm.reuseCredsTitle",
                                                        "复用 AI 翻译凭据",
                                                        "Reuse AI Translation Credentials",
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .text_start_dir()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::t_or(
                                                        "ocr.customVlm.reuseCredsDesc",
                                                        "自动复用「翻译引擎」页签中配置的 OpenAI 兼容接口地址与 API Key；关闭后可单独填写专用识图端点与密钥。",
                                                        "Automatically reuse the OpenAI-compatible Base URL and API key configured in the Translation tab, or turn off to configure dedicated credentials.",
                                                    )),
                                            ),
                                    )
                                    .child(
                                        Switch::new("ocr-custom-vlm-reuse-tr-sw")
                                            .checked(reuse_tr_creds)
                                            .on_change(cx.listener(|this, next, window, cx| {
                                                let nv = *next;
                                                let dom = this
                                                    .domains
                                                    .entry("ocr".to_string())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(
                                                    dom,
                                                    "customVlmReuseTranslateCreds",
                                                    json!(nv),
                                                );
                                                this.call_rpc_media_cb(
                                                    "ocr.updateSettings",
                                                    json!({ "customVlmReuseTranslateCreds": nv }),
                                                    5000,
                                                    window,
                                                    cx,
                                                    move |view, _, _, cx| {
                                                        view.toast_text = Some((
                                                            if nv {
                                                                i18n::t_or_str(
                                                                    "ocr.customVlm.reuseOnToast",
                                                                    "已切换为复用 AI 翻译凭据",
                                                                    "Switched to reusing AI translation credentials",
                                                                )
                                                            } else {
                                                                i18n::t_or_str(
                                                                    "ocr.customVlm.reuseOffToast",
                                                                    "已切换为独立配置识图端点与密钥",
                                                                    "Switched to dedicated vision OCR endpoint and key",
                                                                )
                                                            },
                                                            false,
                                                        ));
                                                        view.fetch_rpc_into("ocr", "ocr.getSettings", json!({}), cx);
                                                        view.fetch_rpc_into("_ocr_status", "ocr.getStatus", json!({}), cx);
                                                    },
                                                );
                                            })),
                                    ),
                            )
                            // 复用态回显当前翻译端点摘要
                            .when(reuse_tr_creds, |box_c| {
                                box_c.child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .px(px(10.0))
                                        .py(px(7.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.surface_bg)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .gap(px(8.0))
                                        .items_center()
                                        .flex_wrap()
                                        .child(lucide_svg("link-2", 13.5).flex_shrink_0().text_color(
                                            if tr_reusable_custom { pal.success } else { pal.warning },
                                        ))
                                        .child(if tr_reusable_custom {
                                            h_dir()
                                                .flex_1()
                                                .min_w_0()
                                                .gap(px(6.0))
                                                .items_center()
                                                .flex_wrap()
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_secondary)
                                                        .child(i18n::t_or(
                                                            "ocr.customVlm.reusingEndpointLabel",
                                                            "当前复用翻译接口：",
                                                            "Reusing translation endpoint:",
                                                        )),
                                                )
                                                .child(inline_code_pill(tr_oai_url.clone(), pal))
                                                .when(tr_has_oai_key, |r| {
                                                    r.child(status_pill(
                                                        pal.success,
                                                        i18n::t_or_str(
                                                            "ocr.customVlm.reusingKeyReady",
                                                            "已复用加密 API Key",
                                                            "Reusing encrypted API key",
                                                        ),
                                                        pal,
                                                    ))
                                                })
                                                .into_any_element()
                                        } else {
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.warning)
                                                .child(i18n::t_or(
                                                    "ocr.customVlm.reuseMissingHint",
                                                    "「翻译引擎」页签尚未配置自定义 OpenAI 兼容接口地址，请先在翻译页配置，或关闭上方开关后单独填写。",
                                                    "No custom OpenAI-compatible endpoint is configured in Translation yet. Configure one there or turn off credential reuse to enter a dedicated URL below.",
                                                ))
                                                .into_any_element()
                                        }),
                                )
                            })
                            // 非复用态展示 Base URL + API Key（带 DPAPI 加密胶囊与清除密钥按钮）
                            .when(!reuse_tr_creds, |box_c| {
                                box_c
                                    .child(flat_divider(pal))
                                    .child(
                                        v_flex()
                                            .w_full()
                                            .min_w_0()
                                            .items_start_dir()
                                            .gap(px(4.0))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::t_or(
                                                        "ocr.customVlm.baseUrlLabel",
                                                        "接口地址 (Base URL)",
                                                        "Endpoint Base URL",
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .child(t3k_input(&url_inp, BTN_H_STANDARD).cleanable(true)),
                                            ),
                                    )
                                    .child(
                                        v_flex()
                                            .w_full()
                                            .min_w_0()
                                            .items_start_dir()
                                            .gap(px(4.0))
                                            .child(
                                                h_dir()
                                                    .w_full()
                                                    .min_w_0()
                                                    .gap(px(7.0))
                                                    .items_center()
                                                    .flex_wrap()
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_secondary)
                                                            .child(i18n::t_or(
                                                                "ocr.customVlm.apiKeyLabel",
                                                                "API Key（本机 DPAPI 加密存储）",
                                                                "API Key (Encrypted Locally via DPAPI)",
                                                            )),
                                                    )
                                                    .when(has_api_key, |r| {
                                                        r.child(
                                                            h_dir()
                                                                .gap(px(5.0))
                                                                .items_center()
                                                                .flex_wrap()
                                                                .child(status_pill(
                                                                    pal.success,
                                                                    i18n::t_or_str(
                                                                        "ocr.customVlm.dpapiSaved",
                                                                        "已 DPAPI 加密保存",
                                                                        "Saved (DPAPI Encrypted)",
                                                                    ),
                                                                    pal,
                                                                ))
                                                                .when(!api_key_masked.is_empty(), |rr| {
                                                                    rr.child(inline_code_pill(
                                                                        api_key_masked.clone(),
                                                                        pal,
                                                                    ))
                                                                }),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                h_dir()
                                                    .w_full()
                                                    .min_w_0()
                                                    .gap(px(8.0))
                                                    .items_center()
                                                    .child(
                                                        div().flex_1().min_w_0().child(
                                                            t3k_input(&key_inp, BTN_H_STANDARD)
                                                                .mask_toggle()
                                                                .cleanable(true),
                                                        ),
                                                    )
                                                    .when(has_api_key, |r| {
                                                        r.child(
                                                            std_button(
                                                                "ocr-custom-vlm-clear-key",
                                                                i18n::tr_zh_str("清除密钥"),
                                                                BTN_H_STANDARD,
                                                            )
                                                            .outline()
                                                            .flex_shrink_0()
                                                            .icon(t3k_btn_icon("trash-2"))
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    key_for_clear.update(
                                                                        cx,
                                                                        |s, cx| {
                                                                            s.set_value("", window, cx)
                                                                        },
                                                                    );
                                                                    this.call_rpc_media_cb(
                                                                        "ocr.updateSettings",
                                                                        json!({ "clearCustomVlmApiKey": true }),
                                                                        5000,
                                                                        window,
                                                                        cx,
                                                                        |view, _, _, cx| {
                                                                            view.toast_text = Some((
                                                                                i18n::t_or_str(
                                                                                    "ocr.customVlm.keyClearedToast",
                                                                                    "已清除已保存的多模态识图 API Key",
                                                                                    "Cleared saved custom vision OCR API key",
                                                                                ),
                                                                                false,
                                                                            ));
                                                                            view.fetch_rpc_into("ocr", "ocr.getSettings", json!({}), cx);
                                                                            view.fetch_rpc_into("_ocr_status", "ocr.getStatus", json!({}), cx);
                                                                        },
                                                                    );
                                                                },
                                                            )),
                                                        )
                                                    }),
                                            ),
                                    )
                            }),
                    )
                    // 3. 模型名称（完全自由文本输入，绝不写死固定下拉列表）
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .items_start_dir()
                            .gap(px(4.5))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(i18n::t_or(
                                        "ocr.customVlm.modelLabel",
                                        "视觉模型名称（完全自由填写）",
                                        "Vision Model Name (Free-Form Input)",
                                    )),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .child(t3k_input(&model_inp, BTN_H_STANDARD).cleanable(true)),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or(
                                        "ocr.customVlm.modelHint",
                                        "直接填写目标服务端支持的视觉模型 ID（如 gpt-4o-mini / qwen-vl-max / gemini-2.5-flash / llava），支持云端 API 与本地 Ollama / vLLM。",
                                        "Enter any vision-capable model ID supported by your endpoint (e.g. gpt-4o-mini, qwen-vl-max, gemini-2.5-flash, llava), including cloud APIs and local Ollama / vLLM.",
                                    )),
                            ),
                    )
                    // 4. 本地 OCR 自动后备 + 请求超时控制（双栏自适应）
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row_dir())
                            .gap(px(10.0))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w_0()
                                    .p(px(11.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .items_center()
                                    .justify_between()
                                    .gap(px(10.0))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .items_start_dir()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::t_or(
                                                        "ocr.customVlm.fallbackTitle",
                                                        "本地 OCR 自动后备",
                                                        "Auto Local OCR Fallback",
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .text_start_dir()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::t_or(
                                                        "ocr.customVlm.fallbackDesc",
                                                        "网络异常、超时或接口报错时自动无缝切回本地 OCR 引擎",
                                                        "Automatically falls back to local OCR on network error, timeout, or API failure",
                                                    )),
                                            ),
                                    )
                                    .child(
                                        Switch::new("ocr-custom-vlm-fallback-sw")
                                            .checked(fallback_local)
                                            .on_change(cx.listener(|this, next, window, cx| {
                                                let nv = *next;
                                                let dom = this
                                                    .domains
                                                    .entry("ocr".to_string())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(
                                                    dom,
                                                    "customVlmFallbackLocal",
                                                    json!(nv),
                                                );
                                                this.call_rpc_media_cb(
                                                    "ocr.updateSettings",
                                                    json!({ "customVlmFallbackLocal": nv }),
                                                    5000,
                                                    window,
                                                    cx,
                                                    move |view, _, _, cx| {
                                                        view.toast_text = Some((
                                                            if nv {
                                                                i18n::t_or_str(
                                                                    "ocr.customVlm.fallbackOnToast",
                                                                    "已开启本地 OCR 自动后备保护",
                                                                    "Enabled automatic local OCR fallback",
                                                                )
                                                            } else {
                                                                i18n::t_or_str(
                                                                    "ocr.customVlm.fallbackOffToast",
                                                                    "已关闭本地 OCR 自动后备",
                                                                    "Disabled automatic local OCR fallback",
                                                                )
                                                            },
                                                            false,
                                                        ));
                                                        view.fetch_rpc_into("ocr", "ocr.getSettings", json!({}), cx);
                                                    },
                                                );
                                            })),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .p(px(11.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .items_start_dir()
                                    .gap(px(6.0))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::t_or(
                                                        "ocr.customVlm.timeoutTitle",
                                                        "请求超时时间",
                                                        "Request Timeout",
                                                    )),
                                            )
                                            .child(
                                                h_dir()
                                                    .flex_shrink_0()
                                                    .gap(px(4.0))
                                                    .items_center()
                                                    .child(
                                                        std_button("ocr-vlm-to-dec", "-", BTN_H_COMPACT)
                                                            .outline()
                                                            .disabled(timeout_sec <= 3)
                                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                                let next_ms = clamp_custom_vlm_timeout_ms(
                                                                    (timeout_sec - 5).max(3) * 1000,
                                                                );
                                                                let dom = this
                                                                    .domains
                                                                    .entry("ocr".to_string())
                                                                    .or_insert_with(|| json!({}));
                                                                write_dotted_value(
                                                                    dom,
                                                                    "customVlmTimeoutMs",
                                                                    json!(next_ms),
                                                                );
                                                                this.call_rpc_media_cb(
                                                                    "ocr.updateSettings",
                                                                    json!({ "customVlmTimeoutMs": next_ms }),
                                                                    5000,
                                                                    window,
                                                                    cx,
                                                                    |view, _, _, cx| {
                                                                        view.fetch_rpc_into("ocr", "ocr.getSettings", json!({}), cx);
                                                                    },
                                                                );
                                                            })),
                                                    )
                                                    .child(
                                                        div()
                                                            .px(px(8.0))
                                                            .h(crate::typography::spx(BTN_H_COMPACT))
                                                            .rounded(px(R_CONTROL))
                                                            .bg(pal.surface_bg)
                                                            .border_1()
                                                            .border_color(pal.border_hairline)
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .font_family(cached_mono_font_family())
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(pal.text_primary)
                                                            .tabular_nums()
                                                            .child(ltr_isolate(&format!("{timeout_sec}s"))),
                                                    )
                                                    .child(
                                                        std_button("ocr-vlm-to-inc", "+", BTN_H_COMPACT)
                                                            .outline()
                                                            .disabled(timeout_sec >= 60)
                                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                                let next_ms = clamp_custom_vlm_timeout_ms(
                                                                    (timeout_sec + 5).min(60) * 1000,
                                                                );
                                                                let dom = this
                                                                    .domains
                                                                    .entry("ocr".to_string())
                                                                    .or_insert_with(|| json!({}));
                                                                write_dotted_value(
                                                                    dom,
                                                                    "customVlmTimeoutMs",
                                                                    json!(next_ms),
                                                                );
                                                                this.call_rpc_media_cb(
                                                                    "ocr.updateSettings",
                                                                    json!({ "customVlmTimeoutMs": next_ms }),
                                                                    5000,
                                                                    window,
                                                                    cx,
                                                                    |view, _, _, cx| {
                                                                        view.fetch_rpc_into("ocr", "ocr.getSettings", json!({}), cx);
                                                                    },
                                                                );
                                                            })),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .gap(px(5.0))
                                            .flex_wrap()
                                            .items_center()
                                            .children([10i64, 20, 30, 45, 60].into_iter().map(|sec| {
                                                let active = timeout_sec == sec;
                                                selectable_chip(
                                                    SharedString::from(format!("ocr-vlm-to-{sec}")),
                                                    format!("{sec}s"),
                                                    active,
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    let next_ms = clamp_custom_vlm_timeout_ms(sec * 1000);
                                                    let dom = this
                                                        .domains
                                                        .entry("ocr".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "customVlmTimeoutMs",
                                                        json!(next_ms),
                                                    );
                                                    this.call_rpc_media_cb(
                                                        "ocr.updateSettings",
                                                        json!({ "customVlmTimeoutMs": next_ms }),
                                                        5000,
                                                        window,
                                                        cx,
                                                        |view, _, _, cx| {
                                                            view.fetch_rpc_into("ocr", "ocr.getSettings", json!({}), cx);
                                                        },
                                                    );
                                                }))
                                            })),
                                    ),
                            ),
                    )
                    // 5. 保存配置 + 测试连接与识图（loading 防重入）
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .gap(px(8.0))
                            .flex_wrap()
                            .items_center()
                            .child(
                                std_button(
                                    "ocr-custom-vlm-save",
                                    i18n::t_or(
                                        "ocr.customVlm.saveBtn",
                                        "保存多模态配置",
                                        "Save Vision OCR Settings",
                                    ),
                                    BTN_H_STANDARD,
                                )
                                .primary()
                                .icon(t3k_btn_icon("check"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let u = url_for_save.read(cx).value().trim().to_string();
                                    let m = model_for_save.read(cx).value().trim().to_string();
                                    let k = key_for_save.read(cx).value().trim().to_string();
                                    let payload = build_ocr_custom_vlm_update_payload(
                                        true,
                                        reuse_tr_creds,
                                        &u,
                                        &k,
                                        &m,
                                        fallback_local,
                                        timeout_ms,
                                    );
                                    let k_clear = key_for_save.clone();
                                    this.call_rpc_media_cb(
                                        "ocr.updateSettings",
                                        payload,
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
                                                        i18n::t_or_str(
                                                            "ocr.customVlm.saveFailed",
                                                            "保存自定义多模态识图配置失败",
                                                            "Failed to save custom vision OCR settings",
                                                        )
                                                    });
                                                view.toast_text = Some((err, true));
                                                return;
                                            }
                                            k_clear.update(cx, |s, cx| s.set_value("", window, cx));
                                            view.toast_text = Some((
                                                i18n::t_or_str(
                                                    "ocr.customVlm.savedToast",
                                                    "已保存自定义多模态识图配置",
                                                    "Saved custom multimodal vision OCR settings",
                                                ),
                                                false,
                                            ));
                                            view.fetch_rpc_into("ocr", "ocr.getSettings", json!({}), cx);
                                            view.fetch_rpc_into("_ocr_status", "ocr.getStatus", json!({}), cx);
                                        },
                                    );
                                })),
                            )
                            .child(
                                std_button(
                                    "ocr-custom-vlm-test",
                                    if vlm_testing {
                                        i18n::t_or(
                                            "ocr.customVlm.testingBtn",
                                            "正在测试连接与识图...",
                                            "Testing Vision OCR...",
                                        )
                                    } else {
                                        i18n::t_or(
                                            "ocr.customVlm.testBtn",
                                            "测试连接与识图",
                                            "Test Connection & OCR",
                                        )
                                    },
                                    BTN_H_STANDARD,
                                )
                                .outline()
                                .disabled(vlm_testing)
                                .icon(t3k_btn_icon("zap"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if *this.ui_flags.get("ocr_vlm_testing").unwrap_or(&false) {
                                        return;
                                    }
                                    let u = url_for_test.read(cx).value().trim().to_string();
                                    let m = model_for_test.read(cx).value().trim().to_string();
                                    let k = key_for_test.read(cx).value().trim().to_string();
                                    let payload = build_ocr_custom_vlm_test_payload(
                                        reuse_tr_creds,
                                        &u,
                                        &k,
                                        &m,
                                        timeout_ms,
                                    );
                                    this.ui_flags.insert("ocr_vlm_testing".into(), true);
                                    this.ui_values.remove("ocr_vlm_test_res");
                                    cx.notify();
                                    this.call_rpc_media_cb(
                                        "ocr.testCustomVlm",
                                        payload,
                                        (timeout_ms as u64).saturating_add(8000),
                                        window,
                                        cx,
                                        |view, resp, _, _| {
                                            view.ui_flags.insert("ocr_vlm_testing".into(), false);
                                            let ok = resp
                                                .get("success")
                                                .and_then(Value::as_bool)
                                                .unwrap_or(false);
                                            let lat = resp
                                                .get("latencyMs")
                                                .and_then(Value::as_i64)
                                                .unwrap_or(0);
                                            view.ui_values
                                                .insert("ocr_vlm_test_res".into(), resp.clone());
                                            if ok {
                                                let lat_s = lat.to_string();
                                                view.toast_text = Some((
                                                    tools3000_settings_model::i18n::format_interpolated(
                                                        &i18n::t_or_str(
                                                            "ocr.customVlm.testPassToast",
                                                            "多模态识图测试通过，耗时 {{ms}} ms",
                                                            "Vision OCR test passed in {{ms}} ms",
                                                        ),
                                                        &[("ms", lat_s.as_str())],
                                                        crate::i18n::is_rtl(),
                                                    ),
                                                    false,
                                                ));
                                            } else {
                                                let err_raw = resp
                                                    .get("error")
                                                    .and_then(Value::as_str)
                                                    .filter(|s| !s.trim().is_empty())
                                                    .map(String::from)
                                                    .or_else(|| {
                                                        resp.get("errorCode")
                                                            .and_then(Value::as_str)
                                                            .filter(|s| !s.trim().is_empty())
                                                            .map(friendly_backend_error)
                                                    })
                                                    .unwrap_or_else(|| {
                                                        i18n::t_or_str(
                                                            "ocr.customVlm.testFailFallback",
                                                            "自定义多模态识图测试失败",
                                                            "Custom vision OCR test failed",
                                                        )
                                                    });
                                                view.toast_text = Some((err_raw, true));
                                            }
                                        },
                                    );
                                })),
                            ),
                    )
                    // 6. 原地实测诊断结果面板（成功：耗时/行数/坐标能力/样本预览；失败：错误码与清晰原因）
                    .when_some(vlm_test_res, |col, res| {
                        let ok = res
                            .get("success")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        let latency_ms = res.get("latencyMs").and_then(Value::as_i64).unwrap_or(0);
                        let line_count = res.get("lineCount").and_then(Value::as_i64).unwrap_or(0);
                        let has_bboxes = res
                            .get("hasBboxes")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        let model_used = res
                            .get("model")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .unwrap_or("")
                            .to_string();
                        let recognized = res
                            .get("recognizedText")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .unwrap_or("")
                            .to_string();
                        let err_code = res
                            .get("errorCode")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .unwrap_or("")
                            .to_string();
                        let err_text = res
                            .get("error")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(String::from)
                            .unwrap_or_else(|| {
                                if !err_code.is_empty() {
                                    friendly_backend_error(&err_code)
                                } else {
                                    i18n::t_or_str(
                                        "ocr.customVlm.testFailFallback",
                                        "自定义多模态识图测试失败",
                                        "Custom vision OCR test failed",
                                    )
                                }
                            });
                        let lines_s = line_count.to_string();
                        let lines_badge = tools3000_settings_model::i18n::format_interpolated(
                            &i18n::t_or_str(
                                "ocr.customVlm.testLineCount",
                                "识别 {{count}} 行",
                                "{{count}} lines detected",
                            ),
                            &[("count", lines_s.as_str())],
                            crate::i18n::is_rtl(),
                        );

                        col.child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .p(px(12.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(if ok { pal.border_subtle } else { pal.danger })
                                .gap(px(7.0))
                                .child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(6.0))
                                        .items_center()
                                        .flex_wrap()
                                        .child(status_pill(
                                            if ok { pal.success } else { pal.danger },
                                            if ok {
                                                i18n::t_or_str(
                                                    "ocr.customVlm.testPassBadge",
                                                    "识图测试通过",
                                                    "OCR Test Passed",
                                                )
                                            } else {
                                                i18n::t_or_str(
                                                    "ocr.customVlm.testFailBadge",
                                                    "识图测试失败",
                                                    "OCR Test Failed",
                                                )
                                            },
                                            pal,
                                        ))
                                        .when(!model_used.is_empty(), |r| {
                                            r.child(inline_code_pill(model_used, pal))
                                        })
                                        .when(latency_ms > 0, |r| {
                                            r.child(inline_code_pill(format!("{latency_ms} ms"), pal))
                                        })
                                        .when(ok, |r| {
                                            r.child(micro_tag(lines_badge, false, pal)).child(
                                                status_pill(
                                                    if has_bboxes {
                                                        pal.success
                                                    } else {
                                                        pal.text_muted
                                                    },
                                                    if has_bboxes {
                                                        i18n::t_or_str(
                                                            "ocr.customVlm.bboxYes",
                                                            "返回行级坐标 · 支持原位贴回翻译",
                                                            "Line bboxes returned · In-place translation ready",
                                                        )
                                                    } else {
                                                        i18n::t_or_str(
                                                            "ocr.customVlm.bboxNo",
                                                            "未返回坐标 · 自动降级纯文本展示",
                                                            "No bboxes · Auto plain-text display",
                                                        )
                                                    },
                                                    pal,
                                                ),
                                            )
                                        })
                                        .when(!ok && !err_code.is_empty(), |r| {
                                            r.child(inline_code_pill(err_code, pal))
                                        }),
                                )
                                .child(if ok {
                                    let preview = if recognized.is_empty() {
                                        i18n::t_or_str(
                                            "ocr.customVlm.testEmptySample",
                                            "接口已返回成功状态，但测试图未识别出文本内容。",
                                            "Endpoint returned success, but no text was extracted from the test image.",
                                        )
                                    } else {
                                        recognized
                                    };
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .p(px(9.0))
                                        .rounded(px(R_CHIP))
                                        .bg(pal.surface_bg)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .gap(px(3.0))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(i18n::t_or(
                                                    "ocr.customVlm.testSampleLabel",
                                                    "内置测试图实际识别样本：",
                                                    "Recognized sample from built-in test image:",
                                                )),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .text_start_dir()
                                                .font_family(cached_mono_font_family())
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .line_height(crate::typography::spx(18.0))
                                                .text_color(pal.text_primary)
                                                .child(preview),
                                        )
                                        .into_any_element()
                                } else {
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .text_start_dir()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .line_height(crate::typography::spx(18.0))
                                        .text_color(pal.danger)
                                        .child(err_text)
                                        .into_any_element()
                                }),
                        )
                    })
                    // 7. 工作流联动说明
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .gap(px(6.0))
                            .items_start()
                            .child(
                                lucide_svg("info", 13.0)
                                    .flex_shrink_0()
                                    .mt(px(2.0))
                                    .text_color(pal.text_muted),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .line_height(crate::typography::spx(17.5))
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or(
                                        "ocr.customVlm.workflowNote",
                                        "启用后将自动接入「截屏 → 自定义识图 → 翻译 → 原位贴回」全链路；若模型未返回文字坐标，将自动平滑降级为纯文本展示。",
                                        "Once enabled, this automatically integrates with Capture -> Custom Vision OCR -> Translate -> In-place Overlay. If the model omits bounding boxes, results degrade smoothly to plain text.",
                                    )),
                            ),
                    )
            })
    }

}
