// ─────────────────────────────────────────────────────────────────────────────
// settings_media/ocr_translate.rs — 3 场景渐进式翻译通道与 BYOK 预设工作台
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

/// Bilibili Index-Translate 免费 AI 翻译默认地址与 3 档模型
pub(super) const INDEX_TRANSLATE_BASE_URL: &str = "https://index-translate.bilibili.com/v1";

pub(super) const INDEX_TRANSLATE_MODELS: &[(&str, &str, &str)] = &[
    ("Index-Translate-2B", "极速 2B", "毫秒低延迟，适合高频划词速查"),
    ("Index-Translate-9B", "均衡 9B (推荐)", "速度与译文自然度最佳平衡"),
    ("Index-Translate-35B-A3B", "旗舰 35B-A3B", "长句语境与技术术语更精准"),
];

/// BYOK 6 大一键预设（含原生 Anthropic Claude）
#[derive(Clone, Copy)]
pub(super) struct TranslateByokPreset {
    id: &'static str,
    label_zh: &'static str,
    label_en: &'static str,
    kind: &'static str, // "openai" | "deepl" | "claude"
    base_url: &'static str,
    model: &'static str,
}

pub(super) const DEFAULT_CLAUDE_BASE_URL: &str = "https://api.anthropic.com/v1";
pub(super) const DEFAULT_CLAUDE_MODEL: &str = "claude-3-5-haiku-latest";

pub(super) const CLAUDE_MODEL_PRESETS: &[(&str, &str, &str)] = &[
    ("claude-3-5-haiku-latest", "Claude 3.5 Haiku（极速）", "Claude 3.5 Haiku (Fast)"),
    ("claude-sonnet-4-20250514", "Claude Sonnet 4（旗舰）", "Claude Sonnet 4 (Flagship)"),
];

pub(super) const TRANSLATE_PROMPT_PRESETS: &[(&str, &str, &str)] = &[
    ("accurate", "精准忠实", "Accurate"),
    ("academic", "学术论文", "Academic"),
    ("natural", "自然口语", "Natural"),
    ("code", "代码技术", "Code & Tech"),
    ("polish", "润色改写", "Polish"),
    ("custom", "自定义", "Custom"),
];

pub(super) const TRANSLATE_BYOK_PRESETS: &[TranslateByokPreset] = &[
    TranslateByokPreset {
        id: "openai",
        label_zh: "OpenAI",
        label_en: "OpenAI",
        kind: "openai",
        base_url: "https://api.openai.com/v1",
        model: "gpt-4o-mini",
    },
    TranslateByokPreset {
        id: "claude",
        label_zh: "Claude",
        label_en: "Claude",
        kind: "claude",
        base_url: DEFAULT_CLAUDE_BASE_URL,
        model: DEFAULT_CLAUDE_MODEL,
    },
    TranslateByokPreset {
        id: "deepseek",
        label_zh: "DeepSeek",
        label_en: "DeepSeek",
        kind: "openai",
        base_url: "https://api.deepseek.com/v1",
        model: "deepseek-chat",
    },
    TranslateByokPreset {
        id: "gemini",
        label_zh: "Gemini",
        label_en: "Gemini",
        kind: "openai",
        base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
        model: "gemini-2.5-flash",
    },
    TranslateByokPreset {
        id: "deepl",
        label_zh: "DeepL",
        label_en: "DeepL",
        kind: "deepl",
        base_url: "",
        model: "",
    },
    TranslateByokPreset {
        id: "ollama",
        label_zh: "Ollama 本地",
        label_en: "Ollama Local",
        kind: "openai",
        base_url: "http://127.0.0.1:11434/v1",
        model: "qwen2.5:7b",
    },
];


pub(super) fn is_bilibili_index_url(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    u == "https://index-translate.bilibili.com"
        || u.starts_with("https://index-translate.bilibili.com/")
}

pub(super) fn is_local_ollama_url(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    u.starts_with("http://127.0.0.1")
        || u.starts_with("https://127.0.0.1")
        || u.starts_with("http://localhost")
        || u.starts_with("https://localhost")
        || u.starts_with("http://[::1]")
        || u.starts_with("https://[::1]")
}


/// 将翻译后端返回的英文通道代码转换为清晰自然的中文说明，杜绝裸英文代码泄漏
pub(super) fn friendly_translate_provider_label(raw: &str) -> String {
    let norm = raw.trim().to_ascii_lowercase();
    match norm.as_str() {
        "" => String::new(),
        "free_auto" | "free" => i18n::tr_zh_str("当前通道：免费聚合（自动兜底）"),
        "edge" | "free_edge" | "microsoft_edge" => i18n::tr_zh_str("当前通道：Microsoft Edge 免费源"),
        "google" | "free_google" => i18n::tr_zh_str("当前通道：Google 免费源"),
        "openai" | "openai_compatible" => i18n::tr_zh_str("当前通道：OpenAI 兼容接口"),
        "deepl" => i18n::tr_zh_str("当前通道：DeepL 专业接口"),
        "claude" | "anthropic" => i18n::t_or_str(
            "",
            "当前通道：Anthropic Claude 原生接口",
            "Channel: Native Anthropic Claude",
        ),
        "index_translate" | "bilibili" => i18n::tr_zh_str("当前通道：免费 AI 翻译 (Index-Translate)"),
        _ => i18n::tr_zh_fmt_str("当前通道：{{v1}}", &[("v1", &format!("{}", raw.trim()))]),
    }
}


impl SettingsAppView {
    /// OCR Tab 2 (`translate`): 3 场景渐进式翻译通道（修复 `"free_auto"` + 免费 AI 3 档 + BYOK 5 预设 + 连通测试回显）
    pub(super) fn render_ocr_translate_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tr = self.domains.get("translate");
        let raw_provider = tr
            .and_then(|v| v.get("provider"))
            .and_then(Value::as_str)
            .unwrap_or("openai")
            .to_string();
        let backend_base_url = tr
            .and_then(|v| v.get("openaiBaseUrl"))
            .and_then(Value::as_str)
            .unwrap_or(INDEX_TRANSLATE_BASE_URL)
            .to_string();
        let backend_model = tr
            .and_then(|v| v.get("openaiModel"))
            .and_then(Value::as_str)
            .unwrap_or("Index-Translate-9B")
            .to_string();
        let free_primary = tr
            .and_then(|v| v.get("freePrimary"))
            .and_then(Value::as_str)
            .unwrap_or("edge")
            .to_string();
        let has_openai_key = tr
            .and_then(|v| v.get("hasOpenaiApiKey"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let openai_masked = tr
            .and_then(|v| v.get("openaiApiKeyMasked"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let backend_deepl_ep = tr
            .and_then(|v| v.get("deeplEndpoint"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let has_deepl_key = tr
            .and_then(|v| v.get("hasDeeplApiKey"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let deepl_masked = tr
            .and_then(|v| v.get("deeplApiKeyMasked"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let backend_claude_url = tr
            .and_then(|v| v.get("claudeBaseUrl"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(DEFAULT_CLAUDE_BASE_URL)
            .to_string();
        let backend_claude_model = tr
            .and_then(|v| v.get("claudeModel"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(DEFAULT_CLAUDE_MODEL)
            .to_string();
        let has_claude_key = tr
            .and_then(|v| v.get("hasClaudeKey").or_else(|| v.get("hasClaudeApiKey")))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let claude_masked = tr
            .and_then(|v| v.get("claudeApiKeyMasked"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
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
        let open_win_hotkey = self
            .domains
            .get("hotkeys")
            .and_then(|h| h.get("Open Translator"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Alt+Shift+T")
            .to_string();
        let target_lang = tr
            .and_then(|v| v.get("targetLang"))
            .and_then(Value::as_str)
            .unwrap_or("zh-Hans")
            .to_string();
        let secondary_lang = tr
            .and_then(|v| v.get("secondaryTargetLang"))
            .and_then(Value::as_str)
            .unwrap_or("en")
            .to_string();
        let timeout_sec = tr
            .and_then(|v| v.get("timeoutSec"))
            .and_then(Value::as_i64)
            .unwrap_or(15);

        // 惰性创建并自动与后端首次同步 BYOK（含 Claude）及风格/术语表输入框
        let url_inp =
            self.get_or_create_input("tr-openai-url", "https://api.openai.com/v1", window, cx);
        let model_inp = self.get_or_create_input("tr-openai-model", "gpt-4o-mini", window, cx);
        let key_inp_ph = if has_openai_key {
            i18n::tr_zh_str("留空保持已保存密钥不变，或粘贴新 Key 覆盖")
        } else {
            i18n::tr_zh_str("输入 API Key（Ollama 本地无需填写）")
        };
        let key_inp = self.get_or_create_secret_input("tr-openai-key", &key_inp_ph, window, cx);
        let deepl_ep_inp = self.get_or_create_input(
            "tr-deepl-ep",
            &i18n::tr_zh_str("留空自动识别 Free / Pro（或填写自定义代理 Endpoint）"),
            window,
            cx,
        );
        let deepl_key_ph = if has_deepl_key {
            i18n::tr_zh_str("留空保持已保存 DeepL Key 不变，或粘贴新 Key 覆盖")
        } else {
            i18n::tr_zh_str("输入 DeepL Auth Key（例如 xxxx:fx）")
        };
        let deepl_key_inp = self.get_or_create_secret_input("tr-deepl-key", &deepl_key_ph, window, cx);
        let claude_url_inp = self.get_or_create_input(
            "tr-claude-url-wb",
            DEFAULT_CLAUDE_BASE_URL,
            window,
            cx,
        );
        let claude_model_inp = self.get_or_create_input(
            "tr-claude-model-wb",
            DEFAULT_CLAUDE_MODEL,
            window,
            cx,
        );
        let claude_key_ph = if has_claude_key {
            i18n::t_or_str(
                "",
                "留空保持已保存 Claude Key 不变，或粘贴新 Key 覆盖",
                "Leave blank to keep saved Claude key, or paste a new key",
            )
        } else {
            i18n::t_or_str(
                "",
                "输入 Anthropic API Key（例如 sk-ant-...）",
                "Enter Anthropic API Key (e.g. sk-ant-...)",
            )
        };
        let claude_key_inp =
            self.get_or_create_secret_input("tr-claude-key-wb", &claude_key_ph, window, cx);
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

        // 当后端值首次返回或变化时同步未编辑草稿
        let sync_pairs: &[(&str, &gpui_kit::Entity<InputState>, &str)] = &[
            ("tr-openai-url", &url_inp, &backend_base_url),
            ("tr-openai-model", &model_inp, &backend_model),
            ("tr-deepl-ep", &deepl_ep_inp, &backend_deepl_ep),
            ("tr-claude-url-wb", &claude_url_inp, &backend_claude_url),
            ("tr-claude-model-wb", &claude_model_inp, &backend_claude_model),
        ];
        for (k, ent, bval) in sync_pairs {
            let prev = self
                .text_input_last_backend
                .get(*k)
                .map(String::as_str)
                .unwrap_or("");
            if prev != *bval {
                let ui_now = ent.read(cx).value().to_string();
                if ui_now == prev || ui_now.is_empty() {
                    let nv = (*bval).to_string();
                    ent.update(cx, |s, cx| s.set_value(nv, window, cx));
                }
                self.text_input_last_backend
                    .insert((*k).to_string(), (*bval).to_string());
            }
        }
        for (k, area, bval) in [
            ("tr-custom-prompt-area", &custom_prompt_area, backend_custom_prompt.as_str()),
            ("tr-glossary-area", &glossary_area, backend_glossary.as_str()),
        ] {
            let prev = self
                .text_input_last_backend
                .get(k)
                .map(String::as_str)
                .unwrap_or("");
            if prev != bval {
                let ui_now = area.read(cx).value().to_string();
                if ui_now == prev || ui_now.is_empty() {
                    let nv = bval.to_string();
                    area.update(cx, |s, cx| s.set_value(nv, window, cx));
                }
                self.text_input_last_backend
                    .insert(k.to_string(), bval.to_string());
            }
        }

        let derived_mode = if raw_provider.eq_ignore_ascii_case("free_auto")
            || raw_provider.eq_ignore_ascii_case("auto_free")
            || raw_provider.eq_ignore_ascii_case("free")
        {
            "free_dual"
        } else if (raw_provider.eq_ignore_ascii_case("openai")
            || raw_provider.eq_ignore_ascii_case("openai_compatible"))
            && is_bilibili_index_url(&backend_base_url)
        {
            "free_ai"
        } else {
            "custom"
        };
        let ui_mode = self
            .ui_strings
            .get("tr_ui_mode")
            .filter(|s| !s.is_empty())
            .map(String::as_str)
            .unwrap_or(derived_mode)
            .to_string();

        let custom_sub = self
            .ui_strings
            .get("tr_custom_sub")
            .filter(|s| matches!(s.as_str(), "openai" | "deepl" | "claude"))
            .map(String::as_str)
            .unwrap_or(if raw_provider.eq_ignore_ascii_case("deepl") {
                "deepl"
            } else if raw_provider.eq_ignore_ascii_case("claude") {
                "claude"
            } else {
                "openai"
            })
            .to_string();

        let cur_url_draft = url_inp.read(cx).value().trim().to_string();
        let is_local_ollama =
            ui_mode == "custom" && custom_sub == "openai" && is_local_ollama_url(&cur_url_draft);

        let badge_text = if is_local_ollama {
            i18n::tr_zh_str("本地离线大模型 (Ollama)")
        } else if ui_mode == "free_ai" {
            i18n::tr_zh_str("公网免费 AI 翻译 (免 Key)")
        } else if ui_mode == "free_dual" {
            i18n::tr_zh_str("免配置双源通道")
        } else if custom_sub == "claude" {
            i18n::t_or_str(
                "",
                "Anthropic Claude 原生通道 (DPAPI 加密)",
                "Anthropic Claude Native (DPAPI)",
            )
        } else {
            i18n::tr_zh_str("自有 API (DPAPI 本地加密)")
        };

        let testing = self.ui_flags.get("tr_testing").copied().unwrap_or(false);
        let test_res = self.ui_values.get("tr_test_res").cloned();

        let url_for_mode = url_inp.clone();
        let model_for_mode = model_inp.clone();
        let url_for_save = url_inp.clone();
        let model_for_save = model_inp.clone();
        let key_for_save = key_inp.clone();
        let dep_for_save = deepl_ep_inp.clone();
        let dkey_for_save = deepl_key_inp.clone();
        let claude_url_for_save = claude_url_inp.clone();
        let claude_model_for_save = claude_model_inp.clone();
        let claude_key_for_save = claude_key_inp.clone();

        let url_for_test = url_inp.clone();
        let model_for_test = model_inp.clone();
        let key_for_test = key_inp.clone();
        let dep_for_test = deepl_ep_inp.clone();
        let dkey_for_test = deepl_key_inp.clone();
        let claude_url_for_test = claude_url_inp.clone();
        let claude_model_for_test = claude_model_inp.clone();
        let claude_key_for_test = claude_key_inp.clone();
        let ui_mode_for_test = ui_mode.clone();
        let custom_sub_for_test = custom_sub.clone();
        let custom_sub_for_save = custom_sub.clone();
        let glossary_line_count = glossary_area
            .read(cx)
            .value()
            .lines()
            .filter(|line| line.contains('=') && !line.trim().starts_with('#'))
            .count();

        v_flex()
            .gap(px(12.0))
            // 顶部高定快捷卡片：直开独立翻译工作台 + 实时快捷键键帽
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
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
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
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::tr_zh_str("下方翻译通道与互译语种同时作用于「全局划词翻译」、「无弹窗原位替换」与「截屏原位译图」。")),
                                            ),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(kbd_combo_compact(&open_win_hotkey, pal))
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
            // 核心 3 场景通道工作台卡
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(14.0))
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
                                    .child(lucide_svg("globe", 15.0).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("翻译通道与凭据工作台")),
                                    ),
                            )
                            .child(status_pill(
                                if is_local_ollama || ui_mode != "custom" {
                                    pal.success
                                } else {
                                    pal.accent
                                },
                                badge_text,
                                pal,
                            )),
                    )
                    // 3 选 1 场景卡片
                    .child(
                        div()
                            .flex()
                            .w_full()
                            .min_w_0()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row_dir())
                            .gap(px(10.0))
                            .children(
                                [
                                    (
                                        "free_ai",
                                        "sparkles",
                                        i18n::tr_zh_str("免费 AI 翻译 (默认)"),
                                        i18n::tr_zh_str("Bilibili Index-Translate · 免 Key 开箱即用，译文自然"),
                                    ),
                                    (
                                        "free_dual",
                                        "zap",
                                        i18n::tr_zh_str("免费极速双源"),
                                        i18n::tr_zh_str("Microsoft Edge / Google 免费双通道自动故障切换"),
                                    ),
                                    (
                                        "custom",
                                        "lock",
                                        i18n::tr_zh_str("自有 API / 本地模型"),
                                        i18n::t_or_str(
                                            "",
                                            "接入 OpenAI / Claude / DeepSeek / Gemini / DeepL 或本地 Ollama",
                                            "Connect OpenAI / Claude / DeepSeek / Gemini / DeepL or local Ollama",
                                        ),
                                    ),
                                ]
                                .into_iter()
                                .map(|(mid, ic, title, desc)| {
                                    let active = ui_mode == mid;
                                    let u_m = url_for_mode.clone();
                                    let m_m = model_for_mode.clone();
                                    let cur_raw_prov = raw_provider.clone();
                                    v_flex()
                                        .id(SharedString::from(format!("tr-scene-{mid}")))
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .p(px(12.0))
                                        .rounded(px(R_CARD))
                                        .bg(if active {
                                            pal.accent_soft
                                        } else {
                                            pal.surface_elevated
                                        })
                                        .border(px(if active { 1.5 } else { 1.0 }))
                                        .border_color(if active {
                                            pal.accent
                                        } else {
                                            pal.border_subtle
                                        })
                                        .hover(move |s| {
                                            s.bg(if active { pal.accent_soft } else { pal.wash })
                                        })
                                        .cursor_pointer()
                                        .gap(px(4.5))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.ui_values.remove("tr_test_res");
                                            this.ui_strings
                                                .insert("tr_ui_mode".into(), mid.to_string());
                                            match mid {
                                                "free_ai" => {
                                                    let cur_m =
                                                        m_m.read(cx).value().trim().to_string();
                                                    let pref_m = if INDEX_TRANSLATE_MODELS
                                                        .iter()
                                                        .any(|(id, _, _)| *id == cur_m)
                                                    {
                                                        cur_m
                                                    } else {
                                                        "Index-Translate-9B".to_string()
                                                    };
                                                    u_m.update(cx, |s, cx| {
                                                        s.set_value(
                                                            INDEX_TRANSLATE_BASE_URL,
                                                            window,
                                                            cx,
                                                        )
                                                    });
                                                    m_m.update(cx, |s, cx| {
                                                        s.set_value(pref_m.clone(), window, cx)
                                                    });
                                                    let dom = this
                                                        .domains
                                                        .entry("translate".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "provider",
                                                        json!("openai"),
                                                    );
                                                    write_dotted_value(
                                                        dom,
                                                        "openaiBaseUrl",
                                                        json!(INDEX_TRANSLATE_BASE_URL),
                                                    );
                                                    write_dotted_value(
                                                        dom,
                                                        "openaiModel",
                                                        json!(pref_m),
                                                    );
                                                    this.invoke_host_action_and_refresh(
                                                        "translate.updateSettings",
                                                        json!({
                                                            "provider": "openai",
                                                            "openaiBaseUrl": INDEX_TRANSLATE_BASE_URL,
                                                            "openaiModel": pref_m,
                                                        }),
                                                        i18n::tr_zh_str("已切换为免费 AI 翻译 (Index-Translate)"),
                                                        "ocr",
                                                        cx,
                                                    );
                                                }
                                                "free_dual" => {
                                                    let dom = this
                                                        .domains
                                                        .entry("translate".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "provider",
                                                        json!("free_auto"),
                                                    );
                                                    this.invoke_host_action_and_refresh(
                                                        "translate.updateSettings",
                                                        json!({ "provider": "free_auto" }),
                                                        i18n::tr_zh_str("已切换为免费聚合（自动兜底）双源通道"),
                                                        "ocr",
                                                        cx,
                                                    );
                                                }
                                                _ => {
                                                    if cur_raw_prov.eq_ignore_ascii_case("deepl") {
                                                        this.ui_strings.insert(
                                                            "tr_custom_sub".into(),
                                                            "deepl".into(),
                                                        );
                                                    } else if cur_raw_prov
                                                        .eq_ignore_ascii_case("claude")
                                                    {
                                                        this.ui_strings.insert(
                                                            "tr_custom_sub".into(),
                                                            "claude".into(),
                                                        );
                                                    } else {
                                                        this.ui_strings.insert(
                                                            "tr_custom_sub".into(),
                                                            "openai".into(),
                                                        );
                                                        let u_now =
                                                            u_m.read(cx).value().trim().to_string();
                                                        if u_now.is_empty()
                                                            || is_bilibili_index_url(&u_now)
                                                        {
                                                            u_m.update(cx, |s, cx| {
                                                                s.set_value(
                                                                    "https://api.openai.com/v1",
                                                                    window,
                                                                    cx,
                                                                )
                                                            });
                                                            m_m.update(cx, |s, cx| {
                                                                s.set_value(
                                                                    "gpt-4o-mini",
                                                                    window,
                                                                    cx,
                                                                )
                                                            });
                                                        }
                                                    }
                                                    cx.notify();
                                                }
                                            }
                                        }))
                                        .child(
                                            h_dir()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    h_dir()
                                                        .gap(px(6.0))
                                                        .items_center()
                                                        .child(lucide_svg(ic, 14.0).text_color(
                                                            if active {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_secondary
                                                            },
                                                        ))
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(if active {
                                                                    pal.accent_text
                                                                } else {
                                                                    pal.text_primary
                                                                })
                                                                .child(title),
                                                        ),
                                                )
                                                .when(active, |r| {
                                                    r.child(
                                                        lucide_svg("check", 13.5)
                                                            .text_color(pal.accent_text),
                                                    )
                                                }),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_muted)
                                                .child(desc),
                                        )
                                }),
                            ),
                    )
                    // ── 场景 1 展开：免费 AI 3 档模型选择 ──────────────────────
                    .when(ui_mode == "free_ai", |col| {
                        let m_sel = model_inp.clone();
                        col.child(
                            v_flex()
                                .p(px(13.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(9.0))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(i18n::tr_zh_str("选择免费 AI 模型档位（Bilibili Index-Translate）")),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .w_full()
                                        .min_w_0()
                                        .when(is_narrow, |d| d.flex_col())
                                        .when(!is_narrow, |d| d.flex_row_dir())
                                        .gap(px(8.0))
                                        .children(INDEX_TRANSLATE_MODELS.iter().map(
                                            |(mid, lbl, desc)| {
                                                let active = backend_model
                                                    .eq_ignore_ascii_case(mid);
                                                let mid_s = (*mid).to_string();
                                                let m_c = m_sel.clone();
                                                v_flex()
                                                    .id(SharedString::from(format!("tr-idx-{mid}")))
                                                    .flex_1()
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .p(px(10.0))
                                                    .rounded(px(R_CONTROL))
                                                    .bg(pal.surface_bg)
                                                    .border(px(if active { 1.5 } else { 1.0 }))
                                                    .border_color(if active {
                                                        pal.accent
                                                    } else {
                                                        pal.border_subtle
                                                    })
                                                    .hover(move |s| s.bg(pal.wash))
                                                    .cursor_pointer()
                                                    .gap(px(3.0))
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.ui_values.remove("tr_test_res");
                                                            m_c.update(cx, |s, cx| {
                                                                s.set_value(
                                                                    mid_s.clone(),
                                                                    window,
                                                                    cx,
                                                                )
                                                            });
                                                            let dom = this
                                                                .domains
                                                                .entry("translate".to_string())
                                                                .or_insert_with(|| json!({}));
                                                            write_dotted_value(
                                                                dom,
                                                                "provider",
                                                                json!("openai"),
                                                            );
                                                            write_dotted_value(
                                                                dom,
                                                                "openaiBaseUrl",
                                                                json!(INDEX_TRANSLATE_BASE_URL),
                                                            );
                                                            write_dotted_value(
                                                                dom,
                                                                "openaiModel",
                                                                json!(mid_s),
                                                            );
                                                            this.invoke_host_action_and_refresh(
                                                                "translate.updateSettings",
                                                                json!({
                                                                    "provider": "openai",
                                                                    "openaiBaseUrl": INDEX_TRANSLATE_BASE_URL,
                                                                    "openaiModel": mid_s,
                                                                }),
                                                                i18n::tr_zh_fmt_str(
                                                                    "已切换免费 AI 模型：{{model}}",
                                                                    &[("model", &i18n::tr_zh_str(lbl))],
                                                                ),
                                                                "ocr",
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                                    .child(
                                                        h_dir()
                                                            .items_center()
                                                            .justify_between()
                                                            .child(
                                                                div()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                    .font_weight(
                                                                        FontWeight::SEMIBOLD,
                                                                    )
                                                                    .text_color(if active {
                                                                        pal.accent_text
                                                                    } else {
                                                                        pal.text_primary
                                                                    })
                                                                    .child(i18n::tr_zh(*lbl)),
                                                            )
                                                            .when(active, |r| {
                                                                r.child(
                                                                    lucide_svg("check", 12.5)
                                                                        .text_color(pal.accent_text),
                                                                )
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .text_color(pal.text_muted)
                                                            .child(i18n::tr_zh(*desc)),
                                                    )
                                            },
                                        )),
                                )
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh_str("公共免 Key 服务如遇高峰拥堵将自动回退至免费双源引擎，无需手动干预。")),
                                ),
                        )
                    })
                    // ── 场景 2 展开：免费极速双源首选线路 ──────────────────────
                    .when(ui_mode == "free_dual", |col| {
                        col.child(
                            h_dir()
                                .p(px(13.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(10.0))
                                .child(
                                    v_flex()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(i18n::tr_zh_str("优先尝试引擎（失败自动秒切备用源）")),
                                        )
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(i18n::tr_zh_str("当前通道：免费聚合（自动兜底），免配置并支持 Edge / Google 双源容灾切换")),
                                        ),
                                )
                                .child(
                                    segmented_track(pal)
                                        .child(
                                            segmented_item(
                                                "tr-dual-edge",
                                                i18n::tr_zh_str("Microsoft Edge 优先"),
                                                free_primary.eq_ignore_ascii_case("edge"),
                                                26.0,
                                                pal,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let dom = this
                                                    .domains
                                                    .entry("translate".to_string())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(
                                                    dom,
                                                    "provider",
                                                    json!("free_auto"),
                                                );
                                                write_dotted_value(
                                                    dom,
                                                    "freePrimary",
                                                    json!("edge"),
                                                );
                                                this.invoke_host_action_and_refresh(
                                                    "translate.updateSettings",
                                                    json!({
                                                        "provider": "free_auto",
                                                        "freePrimary": "edge"
                                                    }),
                                                    i18n::tr_zh_str("已设 Edge 为免费双源优先引擎"),
                                                    "ocr",
                                                    cx,
                                                );
                                            })),
                                        )
                                        .child(
                                            segmented_item(
                                                "tr-dual-google",
                                                i18n::tr_zh_str("Google 优先"),
                                                free_primary.eq_ignore_ascii_case("google"),
                                                26.0,
                                                pal,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let dom = this
                                                    .domains
                                                    .entry("translate".to_string())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(
                                                    dom,
                                                    "provider",
                                                    json!("free_auto"),
                                                );
                                                write_dotted_value(
                                                    dom,
                                                    "freePrimary",
                                                    json!("google"),
                                                );
                                                this.invoke_host_action_and_refresh(
                                                    "translate.updateSettings",
                                                    json!({
                                                        "provider": "free_auto",
                                                        "freePrimary": "google"
                                                    }),
                                                    i18n::tr_zh_str("已设 Google 为免费双源优先引擎"),
                                                    "ocr",
                                                    cx,
                                                );
                                            })),
                                        ),
                                ),
                        )
                    })
                    // ── 场景 3 展开：自有 API / 本地模型 (BYOK 5 预设 + 表单) ──
                    .when(ui_mode == "custom", |col| {
                        col.child(
                            v_flex()
                                .p(px(14.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(11.0))
                                // 5 大一键预设芯片
                                .child(
                                    h_dir()
                                        .gap(px(6.0))
                                        .flex_wrap()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(i18n::tr_zh_str("一键预设：")),
                                        )
                                        .children(TRANSLATE_BYOK_PRESETS.iter().map(|pre| {
                                            let active = if pre.kind == "deepl" {
                                                custom_sub == "deepl"
                                            } else if pre.kind == "claude" {
                                                custom_sub == "claude"
                                            } else {
                                                custom_sub == "openai"
                                                    && cur_url_draft
                                                        .eq_ignore_ascii_case(pre.base_url)
                                            };
                                            let p = *pre;
                                            let u_p = url_inp.clone();
                                            let m_p = model_inp.clone();
                                            let cu_p = claude_url_inp.clone();
                                            let cm_p = claude_model_inp.clone();
                                            selectable_chip(
                                                SharedString::from(format!("tr-byok-{}", p.id)),
                                                i18n::t_or_str("", p.label_zh, p.label_en),
                                                active,
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.ui_values.remove("tr_test_res");
                                                this.ui_strings
                                                    .insert("tr_ui_mode".into(), "custom".into());
                                                this.ui_strings.insert(
                                                    "tr_custom_sub".into(),
                                                    p.kind.to_string(),
                                                );
                                                if p.kind == "deepl" {
                                                    let dom = this
                                                        .domains
                                                        .entry("translate".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "provider",
                                                        json!("deepl"),
                                                    );
                                                    this.invoke_host_action_and_refresh(
                                                        "translate.updateSettings",
                                                        json!({ "provider": "deepl" }),
                                                        i18n::tr_zh_str("已切换至 DeepL 专业翻译通道"),
                                                        "ocr",
                                                        cx,
                                                    );
                                                } else if p.kind == "claude" {
                                                    let cur_cu = cu_p.read(cx).value().trim().to_string();
                                                    let eff_cu = if cur_cu.is_empty() {
                                                        p.base_url.to_string()
                                                    } else {
                                                        cur_cu
                                                    };
                                                    let cur_cm = cm_p.read(cx).value().trim().to_string();
                                                    let eff_cm = if cur_cm.is_empty() {
                                                        p.model.to_string()
                                                    } else {
                                                        cur_cm
                                                    };
                                                    cu_p.update(cx, |s, cx| {
                                                        s.set_value(eff_cu.clone(), window, cx)
                                                    });
                                                    cm_p.update(cx, |s, cx| {
                                                        s.set_value(eff_cm.clone(), window, cx)
                                                    });
                                                    let dom = this
                                                        .domains
                                                        .entry("translate".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(dom, "provider", json!("claude"));
                                                    write_dotted_value(dom, "claudeBaseUrl", json!(eff_cu));
                                                    write_dotted_value(dom, "claudeModel", json!(eff_cm));
                                                    this.invoke_host_action_and_refresh(
                                                        "translate.updateSettings",
                                                        json!({
                                                            "provider": "claude",
                                                            "claudeBaseUrl": eff_cu,
                                                            "claudeModel": eff_cm,
                                                        }),
                                                        i18n::t_or_str(
                                                            "",
                                                            "已切换至 Anthropic Claude 原生通道",
                                                            "Switched to native Anthropic Claude provider",
                                                        ),
                                                        "ocr",
                                                        cx,
                                                    );
                                                } else {
                                                    u_p.update(cx, |s, cx| {
                                                        s.set_value(p.base_url, window, cx)
                                                    });
                                                    m_p.update(cx, |s, cx| {
                                                        s.set_value(p.model, window, cx)
                                                    });
                                                    let dom = this
                                                        .domains
                                                        .entry("translate".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "provider",
                                                        json!("openai"),
                                                    );
                                                    write_dotted_value(
                                                        dom,
                                                        "openaiBaseUrl",
                                                        json!(p.base_url),
                                                    );
                                                    write_dotted_value(
                                                        dom,
                                                        "openaiModel",
                                                        json!(p.model),
                                                    );
                                                    this.invoke_host_action_and_refresh(
                                                        "translate.updateSettings",
                                                        json!({
                                                            "provider": "openai",
                                                            "openaiBaseUrl": p.base_url,
                                                            "openaiModel": p.model,
                                                        }),
                                                        i18n::tr_zh_fmt_str(
                                                            "已应用 {{name}} 预设参数",
                                                            &[("name", &i18n::t_or_str("", p.label_zh, p.label_en))],
                                                        ),
                                                        "ocr",
                                                        cx,
                                                    );
                                                }
                                            }))
                                        })),
                                )
                                // OpenAI 兼容 / Claude 原生 / DeepL 具体表单
                                .child(if custom_sub == "claude" {
                                    let cur_claude_model_draft =
                                        claude_model_inp.read(cx).value().trim().to_string();
                                    let cm_preset_inp = claude_model_inp.clone();
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(9.0))
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .flex()
                                                .when(is_narrow, |d| d.flex_col())
                                                .when(!is_narrow, |d| d.flex_row_dir())
                                                .gap(px(10.0))
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap(px(4.0))
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_secondary)
                                                                .child(i18n::t_or(
                                                                    "",
                                                                    "Claude 接口地址 (Base URL)",
                                                                    "Claude API Base URL",
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .min_w_0()
                                                                .child(Input::new(&claude_url_inp).cleanable(true)),
                                                        ),
                                                )
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap(px(4.0))
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_secondary)
                                                                .child(i18n::t_or(
                                                                    "",
                                                                    "Claude 模型名称",
                                                                    "Claude Model",
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .min_w_0()
                                                                .child(Input::new(&claude_model_inp).cleanable(true)),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            h_dir()
                                                .gap(px(6.0))
                                                .flex_wrap()
                                                .items_center()
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_muted)
                                                        .child(i18n::t_or(
                                                            "",
                                                            "推荐模型：",
                                                            "Presets:",
                                                        )),
                                                )
                                                .children(CLAUDE_MODEL_PRESETS.iter().map(|&(mid, lzh, len)| {
                                                    let active = cur_claude_model_draft
                                                        .eq_ignore_ascii_case(mid);
                                                    let m_inp_c = cm_preset_inp.clone();
                                                    selectable_chip(
                                                        SharedString::from(format!("tr-claude-m-{mid}")),
                                                        i18n::t_or_str("", lzh, len),
                                                        active,
                                                        pal,
                                                    )
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        m_inp_c.update(cx, |s, cx| s.set_value(mid, window, cx));
                                                        let dom = this
                                                            .domains
                                                            .entry("translate".to_string())
                                                            .or_insert_with(|| json!({}));
                                                        write_dotted_value(dom, "claudeModel", json!(mid));
                                                        this.invoke_host_action_and_refresh(
                                                            "translate.updateSettings",
                                                            json!({ "provider": "claude", "claudeModel": mid }),
                                                            i18n::t_or_str(
                                                                "",
                                                                "已切换 Claude 模型预设",
                                                                "Updated Claude model preset",
                                                            ),
                                                            "ocr",
                                                            cx,
                                                        );
                                                    }))
                                                })),
                                        )
                                        .child(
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
                                                                .child(i18n::t_or(
                                                                    "",
                                                                    "Claude API Key（本机 DPAPI 加密存储）",
                                                                    "Claude API Key (DPAPI Encrypted)",
                                                                )),
                                                        )
                                                        .when(has_claude_key, |r| {
                                                            r.child(
                                                                h_dir()
                                                                    .gap(px(4.0))
                                                                    .items_center()
                                                                    .child(
                                                                        lucide_svg("shield", 12.5)
                                                                            .text_color(pal.success),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                            .font_weight(FontWeight::MEDIUM)
                                                                            .text_color(pal.success)
                                                                            .child(i18n::tr_zh_str("已安全存储")),
                                                                    )
                                                                    .when(
                                                                        !claude_masked.is_empty(),
                                                                        |rr| {
                                                                            rr.child(inline_code_pill(
                                                                                claude_masked.clone(),
                                                                                pal,
                                                                            ))
                                                                        },
                                                                    ),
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
                                                                Input::new(&claude_key_inp)
                                                                    .mask_toggle()
                                                                    .cleanable(true),
                                                            ),
                                                        )
                                                        .when(has_claude_key, |r| {
                                                            let ck_clr = claude_key_inp.clone();
                                                            r.child(
                                                                std_button(
                                                                    "tr-clr-claude-key",
                                                                    i18n::tr_zh_str("清除密钥"),
                                                                    BTN_H_STANDARD,
                                                                )
                                                                .outline()
                                                                .flex_shrink_0()
                                                                .icon(t3k_btn_icon("trash-2"))
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        ck_clr.update(cx, |s, cx| {
                                                                            s.set_value("", window, cx)
                                                                        });
                                                                        this.invoke_host_action_and_refresh(
                                                                            "translate.updateSettings",
                                                                            json!({ "clearClaudeApiKey": true }),
                                                                            i18n::t_or_str(
                                                                                "",
                                                                                "已清除已保存的 Claude API Key",
                                                                                "Cleared saved Claude API key",
                                                                            ),
                                                                            "ocr",
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                            )
                                                        }),
                                                ),
                                        )
                                        .into_any_element()
                                } else if custom_sub == "openai" {
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(9.0))
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .flex()
                                                .when(is_narrow, |d| d.flex_col())
                                                .when(!is_narrow, |d| d.flex_row_dir())
                                                .gap(px(10.0))
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap(px(4.0))
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_secondary)
                                                                .child(i18n::tr_zh_str("接口地址 (API Base URL)")),
                                                        )
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .min_w_0()
                                                                .child(Input::new(&url_inp).cleanable(true)),
                                                        ),
                                                )
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap(px(4.0))
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_secondary)
                                                                .child(i18n::tr_zh_str("模型名称")),
                                                        )
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .min_w_0()
                                                                .child(Input::new(&model_inp).cleanable(true)),
                                                        ),
                                                ),
                                        )
                                        .child(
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
                                                                .child(i18n::tr_zh_str("API Key（本机加密存储）")),
                                                        )
                                                        .when(has_openai_key, |r| {
                                                            r.child(
                                                                h_dir()
                                                                    .gap(px(4.0))
                                                                    .items_center()
                                                                    .child(
                                                                        lucide_svg("shield", 12.5)
                                                                            .text_color(pal.success),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                            .font_weight(FontWeight::MEDIUM)
                                                                            .text_color(pal.success)
                                                                            .child(i18n::tr_zh_str("已安全存储")),
                                                                    )
                                                                    .when(
                                                                        !openai_masked.is_empty(),
                                                                        |rr| {
                                                                            rr.child(inline_code_pill(
                                                                                openai_masked.clone(),
                                                                                pal,
                                                                            ))
                                                                        },
                                                                    ),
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
                                                                Input::new(&key_inp)
                                                                    .mask_toggle()
                                                                    .cleanable(true),
                                                            ),
                                                        )
                                                        .when(has_openai_key, |r| {
                                                            let k_clr = key_inp.clone();
                                                            r.child(
                                                                std_button(
                                                                    "tr-clr-oai-key",
                                                                    i18n::tr_zh_str("清除密钥"),
                                                                    BTN_H_STANDARD,
                                                                )
                                                                .outline()
                                                                .flex_shrink_0()
                                                                .icon(t3k_btn_icon("trash-2"))
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        k_clr.update(
                                                                            cx,
                                                                            |s, cx| {
                                                                                s.set_value(
                                                                                    "", window, cx,
                                                                                )
                                                                            },
                                                                        );
                                                                        this.invoke_host_action_and_refresh(
                                                                            "translate.updateSettings",
                                                                            json!({ "clearOpenaiApiKey": true }),
                                                                            i18n::tr_zh_str("已清除已保存的 OpenAI API Key"),
                                                                            "ocr",
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                            )
                                                        }),
                                                ),
                                        )
                                        .into_any_element()
                                } else {
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(9.0))
                                        .child(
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
                                                                .child(i18n::tr_zh_str("DeepL 授权密钥（本机加密存储）")),
                                                        )
                                                        .when(has_deepl_key, |r| {
                                                            r.child(
                                                                h_dir()
                                                                    .gap(px(4.0))
                                                                    .items_center()
                                                                    .child(
                                                                        lucide_svg("shield", 12.5)
                                                                            .text_color(pal.success),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                            .font_weight(FontWeight::MEDIUM)
                                                                            .text_color(pal.success)
                                                                            .child(i18n::tr_zh_str("已安全存储")),
                                                                    )
                                                                    .when(
                                                                        !deepl_masked.is_empty(),
                                                                        |rr| {
                                                                            rr.child(inline_code_pill(
                                                                                deepl_masked.clone(),
                                                                                pal,
                                                                            ))
                                                                        },
                                                                    ),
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
                                                                Input::new(&deepl_key_inp)
                                                                    .mask_toggle()
                                                                    .cleanable(true),
                                                            ),
                                                        )
                                                        .when(has_deepl_key, |r| {
                                                            let dk_clr = deepl_key_inp.clone();
                                                            r.child(
                                                                std_button(
                                                                    "tr-clr-dl-key",
                                                                    i18n::tr_zh_str("清除密钥"),
                                                                    BTN_H_STANDARD,
                                                                )
                                                                .outline()
                                                                .flex_shrink_0()
                                                                .icon(t3k_btn_icon("trash-2"))
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        dk_clr.update(
                                                                            cx,
                                                                            |s, cx| {
                                                                                s.set_value(
                                                                                    "", window, cx,
                                                                                )
                                                                            },
                                                                        );
                                                                        this.invoke_host_action_and_refresh(
                                                                            "translate.updateSettings",
                                                                            json!({ "clearDeeplApiKey": true }),
                                                                            i18n::tr_zh_str("已清除已保存的 DeepL Key"),
                                                                            "ocr",
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                            )
                                                        }),
                                                ),
                                        )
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
                                                        .child(i18n::tr_zh_str("DeepL 接口地址（可选，留空自动识别免费版 / 专业版）")),
                                                )
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .min_w_0()
                                                        .child(Input::new(&deepl_ep_inp).cleanable(true)),
                                                ),
                                        )
                                        .into_any_element()
                                }),
                        )
                    })
                    // ── 底部固定操作栏（保存凭据 + 增强连通性测试 + 原地回显卡片） ──
                    .child(
                        v_flex()
                            .gap(px(10.0))
                            .child(flat_divider(pal))
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .flex_wrap()
                                    .items_center()
                                    .when(ui_mode == "custom", |r| {
                                        r.child(
                                            std_button(
                                                "tr-save-byok",
                                                i18n::tr_zh_str("保存凭据与配置"),
                                                BTN_H_STANDARD,
                                            )
                                            .primary()
                                            .icon(t3k_btn_icon("check"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let payload = if custom_sub_for_save == "claude" {
                                                    let u = claude_url_for_save
                                                        .read(cx)
                                                        .value()
                                                        .trim()
                                                        .to_string();
                                                    let m = claude_model_for_save
                                                        .read(cx)
                                                        .value()
                                                        .trim()
                                                        .to_string();
                                                    let k = claude_key_for_save
                                                        .read(cx)
                                                        .value()
                                                        .trim()
                                                        .to_string();
                                                    let mut obj = serde_json::Map::new();
                                                    obj.insert("provider".into(), json!("claude"));
                                                    obj.insert(
                                                        "claudeBaseUrl".into(),
                                                        json!(if u.is_empty() {
                                                            DEFAULT_CLAUDE_BASE_URL.to_string()
                                                        } else {
                                                            u
                                                        }),
                                                    );
                                                    obj.insert(
                                                        "claudeModel".into(),
                                                        json!(if m.is_empty() {
                                                            DEFAULT_CLAUDE_MODEL.to_string()
                                                        } else {
                                                            m
                                                        }),
                                                    );
                                                    if !k.is_empty() {
                                                        obj.insert("claudeApiKey".into(), json!(k));
                                                    }
                                                    Value::Object(obj)
                                                } else if custom_sub_for_save == "openai" {
                                                    let u = url_for_save
                                                        .read(cx)
                                                        .value()
                                                        .trim()
                                                        .to_string();
                                                    let m = model_for_save
                                                        .read(cx)
                                                        .value()
                                                        .trim()
                                                        .to_string();
                                                    let k = key_for_save
                                                        .read(cx)
                                                        .value()
                                                        .trim()
                                                        .to_string();
                                                    let mut obj = serde_json::Map::new();
                                                    obj.insert("provider".into(), json!("openai"));
                                                    obj.insert("openaiBaseUrl".into(), json!(u));
                                                    obj.insert("openaiModel".into(), json!(m));
                                                    if !k.is_empty() {
                                                        obj.insert("openaiApiKey".into(), json!(k));
                                                    }
                                                    Value::Object(obj)
                                                } else {
                                                    let ep = dep_for_save
                                                        .read(cx)
                                                        .value()
                                                        .trim()
                                                        .to_string();
                                                    let k = dkey_for_save
                                                        .read(cx)
                                                        .value()
                                                        .trim()
                                                        .to_string();
                                                    let mut obj = serde_json::Map::new();
                                                    obj.insert("provider".into(), json!("deepl"));
                                                    obj.insert("deeplEndpoint".into(), json!(ep));
                                                    if !k.is_empty() {
                                                        obj.insert("deeplApiKey".into(), json!(k));
                                                    }
                                                    Value::Object(obj)
                                                };
                                                let k_clear = key_for_save.clone();
                                                let dk_clear = dkey_for_save.clone();
                                                let ck_clear = claude_key_for_save.clone();
                                                this.call_rpc_media_cb(
                                                    "translate.updateSettings",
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
                                                                .unwrap_or_else(|| i18n::tr_zh_str("保存翻译凭据失败"));
                                                            view.toast_text = Some((err, true));
                                                            return;
                                                        }
                                                        if let Some(s) = resp.get("settings") {
                                                            view.domains
                                                                .insert("translate".into(), s.clone());
                                                        }
                                                        k_clear.update(cx, |s, cx| {
                                                            s.set_value("", window, cx)
                                                        });
                                                        dk_clear.update(cx, |s, cx| {
                                                            s.set_value("", window, cx)
                                                        });
                                                        ck_clear.update(cx, |s, cx| {
                                                            s.set_value("", window, cx)
                                                        });
                                                        view.toast_text = Some((
                                                            i18n::tr_zh_str("已保存翻译凭据与通道配置"),
                                                            false,
                                                        ));
                                                        view.fetch_domain_for_page("ocr", cx);
                                                    },
                                                );
                                            })),
                                        )
                                    })
                                    .child(
                                        std_button(
                                            "tr-test-conn",
                                            if testing {
                                                i18n::tr_zh_str("正在探测翻译连通性...")
                                            } else {
                                                i18n::tr_zh_str("测试翻译连通性")
                                            },
                                            BTN_H_STANDARD,
                                        )
                                        .when(ui_mode != "custom", |b| b.primary())
                                        .when(ui_mode == "custom", |b| b.outline())
                                        .disabled(testing)
                                        .icon(t3k_btn_icon("zap"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let eff_provider = match ui_mode_for_test.as_str() {
                                                "free_dual" => "free_auto",
                                                "free_ai" => "openai",
                                                _ => custom_sub_for_test.as_str(),
                                            };
                                            let mut cand = serde_json::Map::new();
                                            cand.insert("provider".into(), json!(eff_provider));
                                            cand.insert("targetLang".into(), json!(target_lang));
                                            cand.insert(
                                                "secondaryTargetLang".into(),
                                                json!(secondary_lang),
                                            );
                                            cand.insert("freePrimary".into(), json!(free_primary));
                                            cand.insert("timeoutSec".into(), json!(timeout_sec));
                                            if eff_provider == "openai" {
                                                let u = if ui_mode_for_test == "free_ai" {
                                                    INDEX_TRANSLATE_BASE_URL.to_string()
                                                } else {
                                                    url_for_test.read(cx).value().trim().to_string()
                                                };
                                                let m = model_for_test
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_string();
                                                cand.insert("openaiBaseUrl".into(), json!(u));
                                                cand.insert("openaiModel".into(), json!(m));
                                                let k =
                                                    key_for_test.read(cx).value().trim().to_string();
                                                if ui_mode_for_test == "custom" && !k.is_empty() {
                                                    cand.insert("openaiApiKey".into(), json!(k));
                                                }
                                            } else if eff_provider == "claude" {
                                                let u = claude_url_for_test
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_string();
                                                let m = claude_model_for_test
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_string();
                                                cand.insert(
                                                    "claudeBaseUrl".into(),
                                                    json!(if u.is_empty() {
                                                        DEFAULT_CLAUDE_BASE_URL.to_string()
                                                    } else {
                                                        u
                                                    }),
                                                );
                                                cand.insert(
                                                    "claudeModel".into(),
                                                    json!(if m.is_empty() {
                                                        DEFAULT_CLAUDE_MODEL.to_string()
                                                    } else {
                                                        m
                                                    }),
                                                );
                                                let k = claude_key_for_test
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_string();
                                                if !k.is_empty() {
                                                    cand.insert("claudeApiKey".into(), json!(k));
                                                }
                                            } else if eff_provider == "deepl" {
                                                let ep = dep_for_test
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_string();
                                                cand.insert("deeplEndpoint".into(), json!(ep));
                                                let k = dkey_for_test
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_string();
                                                if !k.is_empty() {
                                                    cand.insert("deeplApiKey".into(), json!(k));
                                                }
                                            }
                                            this.ui_flags.insert("tr_testing".into(), true);
                                            this.ui_values.remove("tr_test_res");
                                            cx.notify();
                                            this.call_rpc_media_cb(
                                                "translate.testConnection",
                                                Value::Object(cand),
                                                (timeout_sec.max(5) as u64 + 5) * 1000,
                                                window,
                                                cx,
                                                |view, resp, _, _| {
                                                    view.ui_flags
                                                        .insert("tr_testing".into(), false);
                                                    let ok = resp
                                                        .get("success")
                                                        .and_then(Value::as_bool)
                                                        .unwrap_or(false);
                                                    let ms = resp
                                                        .get("elapsedMs")
                                                        .and_then(Value::as_i64)
                                                        .unwrap_or(0);
                                                    view.ui_values
                                                        .insert("tr_test_res".into(), resp.clone());
                                                    if ok {
                                                        view.toast_text = Some((
                                                            i18n::tr_zh_fmt_str("翻译通道探测通过，耗时 {{ms}} ms", &[("ms", &format!("{}", ms))]),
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
                            // 原地回显测试结果卡片
                            .when_some(test_res, |col, res| {
                                let ok = res
                                    .get("success")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false);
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

                                col.child(
                                    v_flex()
                                        .p(px(12.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.surface_elevated)
                                        .border_1()
                                        .border_color(if ok {
                                            pal.border_subtle
                                        } else {
                                            pal.danger
                                        })
                                        .gap(px(6.0))
                                        .child(
                                            h_dir()
                                                .gap(px(7.0))
                                                .items_center()
                                                .flex_wrap()
                                                .child(status_pill(
                                                    if ok { pal.success } else { pal.danger },
                                                    if ok { i18n::tr_zh_str("连通正常") } else { i18n::tr_zh_str("探测失败") },
                                                    pal,
                                                ))
                                                .when(!used.is_empty(), |r| {
                                                    r.child(inline_code_pill(
                                                        friendly_translate_provider_label(&used),
                                                        pal,
                                                    ))
                                                })
                                                .when_some(elapsed.filter(|&e| e >= 0), |r, ms| {
                                                    r.child(inline_code_pill(
                                                        format!("{ms} ms"),
                                                        pal,
                                                    ))
                                                }),
                                        )
                                        .child(if ok && !sample.is_empty() {
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_primary)
                                                .child(format!("Hello, Tools3000! -> {sample}"))
                                        } else if ok {
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_secondary)
                                                .child(i18n::tr_zh_str("接口握手成功，通道可用。"))
                                        } else {
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.danger)
                                                .child(err_msg)
                                        }),
                                )
                            }),
                    ),
            )
            // AI 翻译风格预设与专业术语表高定卡片
            .child({
                let prompt_area_save = custom_prompt_area.clone();
                let glossary_area_save = glossary_area.clone();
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
                                    .child(lucide_svg("sparkles", 15.0).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::t_or(
                                                "",
                                                "AI 翻译风格与专业术语表",
                                                "AI Translation Style & Custom Glossary",
                                            )),
                                    ),
                            )
                            .when(glossary_line_count > 0, |r| {
                                let badge = i18n::tr_zh_fmt_str(
                                    "已配置 {{count}} 条术语",
                                    &[("count", &glossary_line_count.to_string())],
                                );
                                r.child(status_pill(pal.accent, badge, pal))
                            }),
                    )
                    // 6 档场景预设分段芯片
                    .child(
                        v_flex()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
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
                                    .children(TRANSLATE_PROMPT_PRESETS.iter().map(|&(pid, lzh, len)| {
                                        let active = active_prompt_preset.eq_ignore_ascii_case(pid);
                                        selectable_chip(
                                            SharedString::from(format!("tr-preset-{pid}")),
                                            i18n::t_or_str("", lzh, len),
                                            active,
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let dom = this
                                                .domains
                                                .entry("translate".to_string())
                                                .or_insert_with(|| json!({}));
                                            write_dotted_value(dom, "promptPreset", json!(pid));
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
                                        }))
                                    })),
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
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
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
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let val = p_save.read(cx).value().to_string();
                                                this.text_input_last_backend.insert(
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
                                            })),
                                        ),
                                )
                                .child(div().w_full().min_w_0().child(Textarea::new(&custom_prompt_area))),
                        )
                    })
                    .child(flat_divider(pal))
                    // 专业术语表
                    .child(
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
                                    .gap(px(8.0))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .items_start_dir()
                                            .gap(px(1.5))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::t_or(
                                                        "",
                                                        "专业术语表（强制统一译名）",
                                                        "Custom Glossary (Enforce Exact Terms)",
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::t_or(
                                                        "",
                                                        "每行一条映射，格式为「术语 = 译文」（以 # 开头视为注释），例如：Workspace = 工作区",
                                                        "One entry per line using 'Term = Translation' (lines starting with # are comments), e.g. Workspace = Project Space",
                                                    )),
                                            ),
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
                                            let val = glossary_area_save.read(cx).value().to_string();
                                            this.text_input_last_backend.insert(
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
                            .child(div().w_full().min_w_0().child(Textarea::new(&glossary_area))),
                    )
            })
    }

}
