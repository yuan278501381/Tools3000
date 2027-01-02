//! `t3k-translate` — 多引擎翻译策略、16 类 BYOK/免 Key 独立槽位隔离、`#552` 反向互译、词典、LLM 补全与 VLM OCR。

pub mod constants;
pub mod dictionary;
pub mod llm_client;
pub mod module;
pub mod policy;
pub mod profiles;
pub mod providers;

pub use constants::{
    ALL_SUPPORTED_PROFILE_KINDS, MAX_COMPARE_ENGINES, MAX_GLOSSARY_ENTRIES, TRANSLATE_MODULE_ID,
};
pub use dictionary::{
    DictMeaning, WordLookupResult, build_dictionary_ai_fallback_prompt, build_free_dictionary_url,
    is_lookup_eligible_word, parse_dictionary_ai_fallback_json, parse_free_dictionary_api_json,
};
pub use llm_client::{
    LlmCompletionExecutor, LlmCompletionResult, LlmEndpointKind, LlmEndpointSpec,
    LlmHttpRequestSpec, OfflineLlmExecutor, ParsedTodoDraft, SseChunkEvent, VlmOcrMode,
    VlmRegionLine, VlmStructuredOcrResult, accumulate_claude_sse_stream,
    accumulate_gemini_sse_stream, accumulate_ollama_ndjson_stream, accumulate_openai_sse_stream,
    build_claude_vision_payload, build_llm_completion_request, build_openai_vision_payload,
    build_structured_region_prompt, build_vlm_prompt_for_mode, extract_json_payload,
    extract_llm_completion_text, parse_openai_sse_line, parse_structured_regions_response,
    parse_todo_ai_breakdown_response, parse_todo_ai_parse_response, parse_vlm_text_response,
    select_best_llm_profile,
};
pub use module::{
    TranslateFeatureModule, TranslateHistoryRecord, TranslateHistoryRecorder, TranslateService,
};
pub use policy::{
    MultiEngineTranslateResult, OpenAiBatchPolicy, ScriptStats, SingleEngineExecutor,
    SingleEngineTranslateResult, analyze_script_stats, build_ai_system_prompt,
    canonicalize_language_code, detect_dominant_source_lang, execute_multi_engine_parallel,
    is_keyless_public_openai_url, is_loopback_http_url, normalize_claude_messages_url,
    normalize_deepl_url, normalize_openai_chat_url, normalize_prompt_preset,
    parse_glossary_entries, resolve_effective_target_language,
    resolve_multi_engine_effective_target_language, resolve_openai_batch_policy,
    sanitize_compare_engines,
};
pub use profiles::{
    TranslationProfile, TranslationProviderKind, TranslationSettings,
    build_isolated_settings_for_profile, default_region_for_kind, find_profile_by_id,
    is_pure_mask_placeholder_secret, is_regional_provider_kind, is_supported_profile_kind,
    is_supported_provider_id, is_valid_profile_id_token, load_settings_from_store,
    mask_api_key_for_ui, merge_profiles_from_ui_json, migrate_legacy_to_profiles,
    normalize_profile_kind, protect_secret_for_storage, resolve_active_profile,
    sanitize_profile_for_storage, save_settings_to_store, serialize_profiles_for_ui_json,
    unprotect_secret_from_storage,
};
pub use providers::{
    BingTranslatorCreds, EdgeParseOutcome, ParsedHttpEndpoint, ProviderHttpRequest,
    build_ali_translate_request, build_azure_translator_request, build_baidu_request,
    build_deepl_request, build_edge_translate_request, build_gemini_translate_request,
    build_google_api_request, build_google_free_request, build_niutrans_request,
    build_ollama_translate_request, build_tencent_tmt_request, build_volc_translate_request,
    build_youdao_request, compute_baidu_sign, compute_youdao_input, compute_youdao_sign,
    default_base_url_for_kind, hmac_sha1_bytes, is_regional_kind, join_google_sentinel_segments,
    merge_cookie_header, normalize_gemini_generate_url, normalize_ollama_chat_url,
    parse_ali_translate_response, parse_azure_translator_response, parse_baidu_response,
    parse_bing_translator_credentials, parse_claude_single_response, parse_claude_sse_line,
    parse_deepl_translate_response, parse_edge_translate_response, parse_gemini_response,
    parse_gemini_sse_line, parse_google_api_response, parse_google_translate_response,
    parse_niutrans_response, parse_ollama_ndjson_line, parse_ollama_response,
    parse_openai_single_response, parse_safe_endpoint_url, parse_tencent_tmt_response,
    parse_volc_translate_response, parse_youdao_response, percent_encode_utf8,
    redact_sensitive_text, sha1_digest, split_google_sentinel_parts, split_long_text_into_chunks,
    strip_think_and_fences, to_ali_lang_code, to_azure_lang_code, to_baidu_lang_code,
    to_deepl_source_lang_code, to_deepl_target_lang_code, to_edge_lang_code, to_google_lang_code,
    to_human_language_name, to_niutrans_lang_code, to_tencent_tmt_lang_code, to_volc_lang_code,
    to_youdao_lang_code,
};

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;
    use t3k_config::ConfigStore;
    use t3k_extension_sdk::{ModuleRegistry, ModuleState, RpcRequest};

    use super::*;

    #[test]
    fn sixteen_profile_kinds_isolation_dpapi_masking_and_empty_key_retention() {
        assert_eq!(ALL_SUPPORTED_PROFILE_KINDS.len(), 16);
        for kind in ALL_SUPPORTED_PROFILE_KINDS {
            assert!(is_supported_profile_kind(kind));
            assert!(is_supported_provider_id(kind));
        }
        assert!(is_supported_provider_id(constants::PROVIDER_AUTO_FREE));
        assert_eq!(
            TranslationProviderKind::parse("google_api"),
            TranslationProviderKind::GoogleApi
        );
        assert_eq!(
            TranslationProviderKind::parse("ali"),
            TranslationProviderKind::AliTranslate
        );
        assert_eq!(
            TranslationProviderKind::parse("youdao_v3"),
            TranslationProviderKind::Youdao
        );
        assert_eq!(
            TranslationProviderKind::parse("gemini"),
            TranslationProviderKind::Gemini
        );
        assert_eq!(
            TranslationProviderKind::parse("ollama"),
            TranslationProviderKind::Ollama
        );

        // DPAPI 密文存盘往返
        let secret = concat!("sk-", "proj-test-key-2026-secret");
        let enc = protect_secret_for_storage(secret);
        assert!(enc.starts_with(constants::DPAPI_SECRET_PREFIX));
        assert!(!enc.contains(secret));
        assert_eq!(unprotect_secret_from_storage(&enc), secret);

        // UTF-8 安全遮罩（含多字节中文绝不崩溃）
        assert_eq!(mask_api_key_for_ui("short"), "********");
        assert_eq!(mask_api_key_for_ui("sk-1234567890abcd"), "sk-1****abcd");
        assert_eq!(mask_api_key_for_ui("密钥一二三四五六七八九十"), "密钥一二****七八九十");

        // 物理凭据隔离：切换到 DeepL 槽位后 OpenAI / Claude 凭据全部物理清零
        let mut base = TranslationSettings::default();
        base.openai_api_key = "sk-openai-secret".to_string();
        base.claude_api_key = "sk-ant-secret".to_string();
        let mut deepl_prof = TranslationProfile::default();
        deepl_prof.id = "my_deepl".to_string();
        deepl_prof.kind = constants::PROVIDER_DEEPL.to_string();
        deepl_prof.display_name = "DeepL Pro".to_string();
        deepl_prof.api_key = "deepl-real-key:fx".to_string();
        let isolated = build_isolated_settings_for_profile(&base, &deepl_prof);
        assert_eq!(isolated.provider, constants::PROVIDER_DEEPL);
        assert_eq!(isolated.deepl_api_key, "deepl-real-key:fx");
        assert!(isolated.openai_api_key.is_empty());
        assert!(isolated.claude_api_key.is_empty());

        // UI 合并：空密钥/掩码串在同 id+kind 下保留旧密钥；切换 kind 绝不继承旧密钥
        let existing = vec![deepl_prof];
        let keep_old = merge_profiles_from_ui_json(
            &json!([{
                "id": "my_deepl",
                "kind": "deepl",
                "displayName": "DeepL Updated",
                "apiKey": ""
            }]),
            &existing,
        )
        .unwrap();
        assert_eq!(keep_old[0].api_key, "deepl-real-key:fx");

        let keep_masked = merge_profiles_from_ui_json(
            &json!([{
                "id": "my_deepl",
                "kind": "deepl",
                "apiKey": "deep****y:fx"
            }]),
            &existing,
        )
        .unwrap();
        assert_eq!(keep_masked[0].api_key, "deepl-real-key:fx");

        let switched_kind = merge_profiles_from_ui_json(
            &json!([{
                "id": "my_deepl",
                "kind": "claude",
                "apiKey": ""
            }]),
            &existing,
        )
        .unwrap();
        assert!(switched_kind[0].api_key.is_empty());

        // UI 脱敏输出绝不含明文与 DPAPI 密文
        let ui_json = serialize_profiles_for_ui_json(&existing).to_string();
        assert!(!ui_json.contains("deepl-real-key:fx"));
        assert!(!ui_json.contains("dpapi:"));
    }

    #[test]
    fn issue_552_reverse_translation_glossary_cap_and_parallel_four_engines() {
        // #552：源语 auto 且目标语 == 第一目标语 (zh-CN)，输入中文自动反向译为 secondary (en)
        let target_zh_input = resolve_multi_engine_effective_target_language(
            &["这是一段需要反向翻译的中文文本".to_string()],
            "auto",
            "zh-CN",
            "zh-CN",
            "en",
            "zh-CN",
        );
        assert_eq!(target_zh_input, "en");

        // #552：输入英文且目标语 == 第一目标语 (zh-CN)，保持译为 zh-CN
        let target_en_input = resolve_multi_engine_effective_target_language(
            &["Hello world from Rust 2024".to_string()],
            "auto",
            "zh-CN",
            "zh-CN",
            "en",
            "zh-CN",
        );
        assert_eq!(target_en_input, "zh-CN");

        // #552：显式指定第三目标语 (ja) 时严格锁定 ja 不翻转
        let locked_ja = resolve_multi_engine_effective_target_language(
            &["这是一段中文文本".to_string()],
            "auto",
            "ja",
            "zh-CN",
            "en",
            "zh-CN",
        );
        assert_eq!(locked_ja, "ja");

        // 术语表解析上限 120 条 + 场景 Prompt 注入
        let mut glossary = String::from("# comment\n");
        for i in 0..140 {
            glossary.push_str(&format!("Term{i} => 术语{i}\n"));
        }
        let parsed_glossary = parse_glossary_entries(&glossary);
        assert_eq!(parsed_glossary.len(), MAX_GLOSSARY_ENTRIES);

        let mut settings = TranslationSettings::default();
        settings.prompt_preset = constants::PROMPT_PRESET_CODE.to_string();
        settings.glossary_text = "Rust -> Rust 语言\nBorrow Checker = 借用检查器".to_string();
        let prompt = build_ai_system_prompt(&settings, "Simplified Chinese", "English", true);
        assert!(prompt.contains("Terminology Glossary"));
        assert!(prompt.contains("Borrow Checker => 借用检查器"));

        // 多引擎并行对照上限 4 家
        struct MockExec;
        impl SingleEngineExecutor for MockExec {
            fn translate_single(
                &self,
                engine_id: &str,
                text: &str,
                _src: &str,
                dst: &str,
                _s: &TranslationSettings,
            ) -> SingleEngineTranslateResult {
                SingleEngineTranslateResult {
                    provider_id: engine_id.to_string(),
                    display_name: engine_id.to_string(),
                    success: true,
                    translated_text: format!("[{engine_id}->{dst}] {text}"),
                    detected_source_lang: "zh-CN".to_string(),
                    elapsed_ms: 5,
                    ..Default::default()
                }
            }
        }
        let five_engines = vec![
            "index_translate".to_string(),
            "edge_free".to_string(),
            "google_free".to_string(),
            "deepl".to_string(),
            "claude".to_string(),
        ];
        let multi = execute_multi_engine_parallel(
            "测试多引擎并发",
            &five_engines,
            "auto",
            "zh-CN",
            "zh-CN",
            &settings,
            &MockExec,
        );
        assert!(multi.any_success);
        assert_eq!(multi.effective_target_lang, "en");
        assert_eq!(multi.results.len(), MAX_COMPARE_ENGINES);
    }

    #[test]
    fn llm_sse_todo_ai_and_vlm_vision_ocr_0_1000_coordinate_restoration() {
        // SSE 流式拼接
        let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"Hello \"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"World\"}}]}\n\ndata: [DONE]\n";
        assert_eq!(accumulate_openai_sse_stream(sse), "Hello World");

        // todo.aiParse 剥离 <think> 与围栏
        let ai_parse_raw = "<think>planning...</think>\n```json\n{\"tasks\":[{\"title\":\"提交季度报表\",\"due_date\":\"2026-12-31\",\"reminder_at\":\"2026-12-31 09:30\",\"recurrence\":\"workdays\",\"important\":true,\"tags\":[\"#工作\"],\"steps\":[\"1. 核对数据\",\"- 导出 PDF\"]}]}\n```";
        let drafts = parse_todo_ai_parse_response(ai_parse_raw).unwrap();
        assert_eq!(drafts.len(), 1);
        assert_eq!(drafts[0].reminder_at, "2026-12-31T09:30");
        assert_eq!(drafts[0].recurrence, "weekdays");
        assert_eq!(drafts[0].tags, vec!["工作"]);
        assert_eq!(drafts[0].steps, vec!["核对数据", "导出 PDF"]);

        // todo.aiBreakdown 去重与序号剥离
        let breakdown = parse_todo_ai_breakdown_response(
            r#"{"steps":["1. 准备材料","2、编写报告","编写报告"]}"#,
        )
        .unwrap();
        assert_eq!(breakdown, vec!["准备材料", "编写报告"]);

        // VlmVisionOcr 0..1000 归一化坐标精确还原为 1920x1080 像素坐标，越界坐标自动降级无坐标不丢文本
        let vlm_raw = r#"<think>ocr</think>{"lines":[{"text":"Hello OCR","bbox":[100,200,500,300]},{"text":"BadBox","bbox":[900,200,100,300]}]}"#;
        let ocr = parse_structured_regions_response(vlm_raw, 1920, 1080);
        assert!(ocr.success);
        assert!(ocr.has_bboxes);
        assert_eq!(ocr.lines.len(), 2);
        assert!(ocr.lines[0].has_bbox);
        assert_eq!(ocr.lines[0].x1, 192);
        assert_eq!(ocr.lines[0].y1, 216);
        assert_eq!(ocr.lines[0].x2, 960);
        assert_eq!(ocr.lines[0].y2, 324);
        assert!(!ocr.lines[1].has_bbox);
        assert_eq!(ocr.lines[1].text, "BadBox");
    }

    #[test]
    fn feature_module_registers_translate_and_todo_ai_rpcs_lazily() {
        struct MockLlm;
        impl LlmCompletionExecutor for MockLlm {
            fn complete(
                &self,
                spec: &LlmEndpointSpec,
                _sys: &str,
                _usr: &str,
            ) -> LlmCompletionResult {
                LlmCompletionResult {
                    success: true,
                    raw_text: r#"{"steps":["第一步","第二步"]}"#.to_string(),
                    model_used: spec.model.clone(),
                    provider_name: spec.display_name.clone(),
                    elapsed_ms: 12,
                    ..Default::default()
                }
            }
        }

        let store = Arc::new(ConfigStore::new());
        let svc = Arc::new(TranslateService::new(store));
        svc.set_llm_executor(Arc::new(MockLlm));
        let mut settings = svc.load_settings();
        let mut byok_openai = TranslationProfile::default();
        byok_openai.id = "byok_openai".to_string();
        byok_openai.kind = constants::PROVIDER_OPENAI_COMPATIBLE.to_string();
        byok_openai.display_name = "OpenAI".to_string();
        byok_openai.base_url = "https://api.openai.com/v1".to_string();
        byok_openai.model = "gpt-4o-mini".to_string();
        byok_openai.api_key = concat!("sk-", "live-1234567890").to_string();
        byok_openai.enabled = true;
        byok_openai.priority = 1;
        settings.profiles.push(byok_openai);
        settings.active_profile_id = "byok_openai".to_string();
        svc.save_settings(&settings).unwrap();

        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(TranslateFeatureModule::new(svc))).unwrap();
        assert_eq!(reg.state_of(TRANSLATE_MODULE_ID), Some(ModuleState::Registered));

        let st = reg.dispatch_rpc(&RpcRequest {
            method: "todo.aiStatus".to_string(),
            trace_id: "trace-tr-1".to_string(),
            payload: json!({}),
        });
        assert!(st.ok);
        assert_eq!(st.data.unwrap()["available"], json!(true));
        assert_eq!(reg.state_of(TRANSLATE_MODULE_ID), Some(ModuleState::Active));

        let bd = reg.dispatch_rpc(&RpcRequest {
            method: "todo.aiBreakdown".to_string(),
            trace_id: "trace-tr-2".to_string(),
            payload: json!({ "title": "发布 v2.0" }),
        });
        assert!(bd.ok);
        assert_eq!(bd.data.unwrap()["steps"], json!(["第一步", "第二步"]));
    }

    #[test]
    fn multi_translate_emits_success_text_error_preset_and_records_history() {
        use std::sync::Mutex;
        struct MockExec {
            captured_presets: Mutex<Vec<String>>,
        }
        impl SingleEngineExecutor for MockExec {
            fn translate_single(
                &self,
                engine_id: &str,
                text: &str,
                _source_lang: &str,
                target_lang: &str,
                settings: &TranslationSettings,
            ) -> SingleEngineTranslateResult {
                self.captured_presets
                    .lock()
                    .unwrap()
                    .push(settings.prompt_preset.clone());
                if engine_id.contains("edge") {
                    return SingleEngineTranslateResult {
                        provider_id: engine_id.to_string(),
                        display_name: "Edge".to_string(),
                        success: false,
                        error_code: "rate_limited".to_string(),
                        error_detail: "429 busy".to_string(),
                        ..Default::default()
                    };
                }
                SingleEngineTranslateResult {
                    provider_id: engine_id.to_string(),
                    display_name: "Google".to_string(),
                    success: true,
                    translated_text: format!("[{target_lang}] {text}"),
                    detected_source_lang: "en".to_string(),
                    ..Default::default()
                }
            }
        }

        let store = Arc::new(ConfigStore::new());
        let svc = Arc::new(TranslateService::new(store));
        let exec = Arc::new(MockExec {
            captured_presets: Mutex::new(Vec::new()),
        });
        svc.set_engine_executor(exec.clone());

        let recorded: Arc<Mutex<Vec<TranslateHistoryRecord>>> = Arc::new(Mutex::new(Vec::new()));
        let rec_clone = Arc::clone(&recorded);
        svc.set_history_recorder(Arc::new(move |entry| {
            rec_clone.lock().unwrap().push(entry.clone());
        }));

        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(TranslateFeatureModule::new(svc))).unwrap();

        let resp = reg.dispatch_rpc(&RpcRequest {
            method: "translate.multiTranslate".to_string(),
            trace_id: "trace-multi-1".to_string(),
            payload: json!({
                "text": "hello",
                "sourceLang": "auto",
                "targetLang": "zh",
                "promptPreset": "academic",
                "engines": ["google_free", "edge_free"]
            }),
        });
        assert!(resp.ok);
        let data = resp.data.unwrap();
        assert_eq!(data["success"], json!(true));
        assert_eq!(data["anySuccess"], json!(true));
        let results = data["results"].as_array().unwrap();
        assert_eq!(results.len(), 2);
        let g = results
            .iter()
            .find(|r| r["providerId"].as_str().unwrap_or("").contains("google"))
            .unwrap();
        let e = results
            .iter()
            .find(|r| r["providerId"].as_str().unwrap_or("").contains("edge"))
            .unwrap();
        assert_eq!(g["text"], json!("[zh-CN] hello"));
        assert_eq!(e["success"], json!(false));
        assert_eq!(e["error"], json!("429 busy"));

        let presets = exec.captured_presets.lock().unwrap();
        assert!(presets.iter().all(|p| p == "academic"));

        let hist = recorded.lock().unwrap();
        assert_eq!(hist.len(), 1);
        assert_eq!(hist[0].source_text, "hello");
        assert_eq!(hist[0].translated_text, "[zh-CN] hello");
        assert_eq!(hist[0].prompt_preset, "academic");

        // 默认 targetLang="auto" 序列化给 UI 时必须按界面语种解析为有效目标语（如 zh-Hans / en），绝不回显 "auto"
        let get_st = reg.dispatch_rpc(&RpcRequest {
            method: "translate.getSettings".to_string(),
            trace_id: "trace-get-st-1".to_string(),
            payload: json!({}),
        });
        assert!(get_st.ok);
        let st_data = get_st.data.unwrap();
        assert_eq!(st_data["targetLang"], json!("zh-Hans"));
        assert_ne!(st_data["targetLang"], json!("auto"));
    }
}
