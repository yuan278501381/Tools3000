//! `TranslateService` 门面与 `t3k-extension-sdk::FeatureModule` 接入实现（注册 `translate.*` 与 `todo.ai*` RPC）。

use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use t3k_config::ConfigStore;
use t3k_extension_sdk::{
    ActivationPolicy, CompatDimension, ConfigSectionSpec, FaultDomain, FeatureModule,
    ModuleDescriptor, RpcError, RpcRegistrationError, RpcRouter,
};
use t3k_logging::t3k_info;

use crate::constants::{MAX_TIMEOUT_MS, MIN_TIMEOUT_MS, TRANSLATE_MODULE_ID};
use crate::llm_client::{
    LlmCompletionExecutor, OfflineLlmExecutor, parse_structured_regions_response,
    parse_todo_ai_breakdown_response, parse_todo_ai_parse_response, select_best_llm_profile,
};
use crate::policy::{
    SingleEngineExecutor, SingleEngineTranslateResult, canonicalize_language_code,
    execute_multi_engine_parallel, resolve_multi_engine_effective_target_language,
};
use crate::profiles::{
    TranslationSettings, load_settings_from_store, mask_api_key_for_ui,
    merge_profiles_from_ui_json, save_settings_to_store, serialize_profiles_for_ui_json,
};

struct OfflineSingleEngineExecutor;

impl SingleEngineExecutor for OfflineSingleEngineExecutor {
    fn translate_single(
        &self,
        engine_id: &str,
        _text: &str,
        _source_lang: &str,
        _target_lang: &str,
        _settings: &TranslationSettings,
    ) -> SingleEngineTranslateResult {
        SingleEngineTranslateResult {
            provider_id: engine_id.to_string(),
            display_name: engine_id.to_string(),
            success: false,
            error_code: "transport_not_attached".to_string(),
            error_detail: "On-demand network transport is not attached".to_string(),
            ..Default::default()
        }
    }
}

/// 单条翻译历史记录输入（供 `TranslateHistoryRecorder` 持久化至本地账本）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslateHistoryRecord {
    pub source_text: String,
    pub translated_text: String,
    pub source_lang: String,
    pub target_lang: String,
    pub provider_id: String,
    pub prompt_preset: String,
}

/// 翻译历史持久化回调（依赖倒置）。
pub type TranslateHistoryRecorder = Arc<dyn Fn(&TranslateHistoryRecord) + Send + Sync>;

/// 翻译设置变更广播回调（供 `t3k-app` 挂载 `domain_sync` / `translate:settingsChanged` 实时同步）。
pub type TranslateSettingsChangedCallback = Arc<dyn Fn(&Value) + Send + Sync>;

const CFG_TRANSLATE_CAPTURE_PRESENTATION: &str = "/translate/capturePresentation";
const CFG_TRANSLATE_ZH_CONVERT_PROFILE: &str = "/translate/zhConvertProfile";

/// 翻译与通用大模型领域门面服务（严格按需联网，零后台静默流量）。
pub struct TranslateService {
    config: Arc<ConfigStore>,
    engine_executor: Mutex<Arc<dyn SingleEngineExecutor>>,
    llm_executor: Mutex<Arc<dyn LlmCompletionExecutor>>,
    history_recorder: Mutex<Option<TranslateHistoryRecorder>>,
    settings_changed_callback: Mutex<Option<TranslateSettingsChangedCallback>>,
}

impl TranslateService {
    pub fn new(config: Arc<ConfigStore>) -> Self {
        Self {
            config,
            engine_executor: Mutex::new(Arc::new(OfflineSingleEngineExecutor)),
            llm_executor: Mutex::new(Arc::new(OfflineLlmExecutor)),
            history_recorder: Mutex::new(None),
            settings_changed_callback: Mutex::new(None),
        }
    }

    pub fn set_history_recorder(&self, recorder: TranslateHistoryRecorder) {
        let mut g = match self.history_recorder.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        *g = Some(recorder);
    }

    /// 注册翻译设置变更广播回调（供宿主层同步划词浮标/三连空格/`domain_sync`）。
    pub fn set_settings_changed_callback(&self, cb: TranslateSettingsChangedCallback) {
        let mut g = match self.settings_changed_callback.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        *g = Some(cb);
    }

    pub fn set_engine_executor(&self, exec: Arc<dyn SingleEngineExecutor>) {
        let mut g = match self.engine_executor.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        *g = exec;
    }

    pub fn set_llm_executor(&self, exec: Arc<dyn LlmCompletionExecutor>) {
        let mut g = match self.llm_executor.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        *g = exec;
    }

    pub fn engine_executor(&self) -> Arc<dyn SingleEngineExecutor> {
        match self.engine_executor.lock() {
            Ok(g) => Arc::clone(&g),
            Err(p) => Arc::clone(&p.into_inner()),
        }
    }

    pub fn llm_executor(&self) -> Arc<dyn LlmCompletionExecutor> {
        match self.llm_executor.lock() {
            Ok(g) => Arc::clone(&g),
            Err(p) => Arc::clone(&p.into_inner()),
        }
    }

    pub fn config(&self) -> &Arc<ConfigStore> {
        &self.config
    }

    pub fn load_settings(&self) -> TranslationSettings {
        load_settings_from_store(&self.config)
    }

    pub fn save_settings(&self, settings: &TranslationSettings) -> Result<bool, String> {
        save_settings_to_store(&self.config, settings)
    }

    /// 将内部配置语种码（含 `"auto"`）解析为 UI 下拉框可呈现的有效目标语种（对齐 `main:PluginTranslateBridge::langToUi`）。
    fn lang_to_ui(raw_lang: &str, fallback_ui_lang: &str) -> String {
        let mut canon = canonicalize_language_code(raw_lang);
        if canon.is_empty() || canon == "auto" {
            canon = canonicalize_language_code(fallback_ui_lang);
        }
        match canon.as_str() {
            "zh-CN" | "auto" | "" => "zh-Hans".to_string(),
            "zh-TW" => "zh-Hant".to_string(),
            "pt-BR" => "pt".to_string(),
            _ => canon,
        }
    }

    /// 序列化脱敏设置供前端消费（严禁输出明文密钥或 DPAPI 密文）。
    pub fn get_ui_settings_json(&self) -> Value {
        let s = self.load_settings();
        let ui_lang = self
            .config
            .get_value("/general/language")
            .and_then(|v| v.as_str().map(str::to_string))
            .filter(|v| !v.trim().is_empty() && v != "auto")
            .unwrap_or_else(|| "zh-CN".to_string());
        let target_ui = Self::lang_to_ui(&s.target_lang, &ui_lang);
        let sec_fallback = if target_ui == "en" { "zh-CN" } else { "en" };
        let secondary_ui = Self::lang_to_ui(&s.secondary_target_lang, sec_fallback);
        json!({
            "provider": s.provider,
            "freePrimary": s.free_primary,
            "targetLang": target_ui,
            "secondaryTargetLang": secondary_ui,
            "openaiBaseUrl": s.openai_base_url,
            "openaiModel": s.openai_model,
            "hasOpenaiApiKey": !s.openai_api_key.is_empty(),
            "openaiApiKeyMasked": mask_api_key_for_ui(&s.openai_api_key),
            "deeplBaseUrl": s.deepl_base_url,
            "hasDeeplApiKey": !s.deepl_api_key.is_empty(),
            "deeplApiKeyMasked": mask_api_key_for_ui(&s.deepl_api_key),
            "claudeBaseUrl": s.claude_base_url,
            "claudeModel": s.claude_model,
            "hasClaudeApiKey": !s.claude_api_key.is_empty(),
            "claudeApiKeyMasked": mask_api_key_for_ui(&s.claude_api_key),
            "promptPreset": s.prompt_preset,
            "customSystemPrompt": s.custom_system_prompt,
            "glossaryText": s.glossary_text,
            "compareEngines": s.compare_engines,
            "activeProfileId": s.active_profile_id,
            "profiles": serialize_profiles_for_ui_json(&s.profiles),
            "timeoutMs": s.timeout_ms,
            "timeoutSec": (s.timeout_ms / 1000).clamp(1, 120),
            "selectionIconEnabled": s.selection_icon_enabled,
            "selectionIconBlacklist": s.selection_icon_blacklist,
            "tripleSpaceTranslateEnabled": s.triple_space_translate_enabled,
            "vlmOcrEnabled": s.vlm_ocr_enabled,
            "vlmOcrModel": s.vlm_ocr_model,
            "capturePresentation": self.config.get_or(
                CFG_TRANSLATE_CAPTURE_PRESENTATION,
                "ephemeral".to_string(),
            ),
            "zhConvertProfile": self.config.get_or(
                CFG_TRANSLATE_ZH_CONVERT_PROFILE,
                "standard".to_string(),
            ),
        })
    }

    pub fn update_settings_from_ui_json(&self, params: &Value) -> Result<Value, String> {
        let mut next = self.load_settings();
        if let Some(obj) = params.as_object() {
            if let Some(v) = obj.get("provider").and_then(Value::as_str) {
                next.provider = v.to_string();
            }
            if let Some(v) = obj.get("freePrimary").and_then(Value::as_str) {
                next.free_primary = v.to_string();
            }
            if let Some(v) = obj.get("targetLang").and_then(Value::as_str) {
                next.target_lang = v.to_string();
            }
            if let Some(v) = obj.get("secondaryTargetLang").and_then(Value::as_str) {
                next.secondary_target_lang = v.to_string();
            }
            if let Some(v) = obj.get("promptPreset").and_then(Value::as_str) {
                next.prompt_preset = v.to_string();
            }
            if let Some(v) = obj.get("customSystemPrompt").and_then(Value::as_str) {
                next.custom_system_prompt = v.to_string();
            }
            if let Some(v) = obj.get("glossaryText").and_then(Value::as_str) {
                next.glossary_text = v.to_string();
            }
            if let Some(v) = obj.get("activeProfileId").and_then(Value::as_str) {
                next.active_profile_id = v.trim().to_string();
            }
            if let Some(arr) = obj.get("compareEngines").and_then(Value::as_array) {
                next.compare_engines = arr
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect();
            }
            if let Some(profiles_val) = obj.get("profiles") {
                next.profiles = merge_profiles_from_ui_json(profiles_val, &next.profiles)?;
            }
            if let Some(v) = obj.get("timeoutMs").and_then(Value::as_i64) {
                next.timeout_ms = (v as i32).clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS);
            } else if let Some(sec) = obj.get("timeoutSec").and_then(Value::as_i64) {
                next.timeout_ms = ((sec * 1000) as i32).clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS);
            }
            if let Some(v) = obj.get("selectionIconEnabled").and_then(Value::as_bool) {
                next.selection_icon_enabled = v;
            }
            if let Some(v) = obj.get("selectionIconBlacklist").and_then(Value::as_str) {
                next.selection_icon_blacklist = v.to_string();
            }
            if let Some(v) = obj.get("tripleSpaceTranslateEnabled").and_then(Value::as_bool) {
                next.triple_space_translate_enabled = v;
            }
            if let Some(v) = obj.get("vlmOcrEnabled").and_then(Value::as_bool) {
                next.vlm_ocr_enabled = v;
            }
            if let Some(v) = obj.get("vlmOcrModel").and_then(Value::as_str) {
                next.vlm_ocr_model = v.trim().to_string();
            }
            if let Some(v) = obj.get("openaiBaseUrl").and_then(Value::as_str) {
                next.openai_base_url = v.trim().to_string();
            }
            if let Some(v) = obj.get("openaiModel").and_then(Value::as_str) {
                next.openai_model = v.trim().to_string();
            }
            if let Some(v) = obj.get("openaiApiKey").and_then(Value::as_str)
                && !v.trim().is_empty()
                && !v.contains("****")
            {
                next.openai_api_key = v.trim().to_string();
            }
            if let Some(v) = obj.get("deeplBaseUrl").and_then(Value::as_str) {
                next.deepl_base_url = v.trim().to_string();
            }
            if let Some(v) = obj.get("deeplApiKey").and_then(Value::as_str)
                && !v.trim().is_empty()
                && !v.contains("****")
            {
                next.deepl_api_key = v.trim().to_string();
            }
            if let Some(v) = obj.get("claudeBaseUrl").and_then(Value::as_str) {
                next.claude_base_url = v.trim().to_string();
            }
            if let Some(v) = obj.get("claudeModel").and_then(Value::as_str) {
                next.claude_model = v.trim().to_string();
            }
            if let Some(v) = obj.get("claudeApiKey").and_then(Value::as_str)
                && !v.trim().is_empty()
                && !v.contains("****")
            {
                next.claude_api_key = v.trim().to_string();
            }
        }
        self.save_settings(&next)?;
        if let Some(obj) = params.as_object() {
            if let Some(v) = obj.get("capturePresentation").and_then(Value::as_str) {
                let normalized = v.trim();
                if matches!(normalized, "ephemeral" | "workbench" | "pin") {
                    self.config.set_value(
                        CFG_TRANSLATE_CAPTURE_PRESENTATION,
                        Value::String(normalized.to_string()),
                    )?;
                }
            }
            if let Some(v) = obj.get("zhConvertProfile").and_then(Value::as_str) {
                let normalized = v.trim();
                if !normalized.is_empty() {
                    self.config.set_value(
                        CFG_TRANSLATE_ZH_CONVERT_PROFILE,
                        Value::String(normalized.to_string()),
                    )?;
                }
            }
        }
        let serialized = self.get_ui_settings_json();
        let cb_opt = match self.settings_changed_callback.lock() {
            Ok(g) => g.clone(),
            Err(p) => p.into_inner().clone(),
        };
        if let Some(cb) = cb_opt {
            cb(&serialized);
        }
        Ok(serialized)
    }
}

/// OCP `FeatureModule` 实现（默认惰性激活 `LazyOnCommand`）。
pub struct TranslateFeatureModule {
    service: Arc<TranslateService>,
}

impl TranslateFeatureModule {
    pub fn new(service: Arc<TranslateService>) -> Self {
        Self { service }
    }

    pub fn service(&self) -> &Arc<TranslateService> {
        &self.service
    }
}

impl FeatureModule for TranslateFeatureModule {
    fn descriptor(&self) -> ModuleDescriptor {
        ModuleDescriptor {
            id: TRANSLATE_MODULE_ID.to_string(),
            i18n_namespace: "translate".to_string(),
            fault_domain: FaultDomain::CoreHost,
            activation_policy: ActivationPolicy::LazyOnCommand,
            hotkeys: Vec::new(),
            config_sections: vec![ConfigSectionSpec {
                section_pointer: "/translate".to_string(),
                schema_version: 2,
                defaults: json!({
                    "provider": "openai_compatible",
                    "freePrimary": "edge",
                    "targetLang": "auto",
                    "secondaryTargetLang": "en",
                    "promptPreset": "accurate",
                }),
            }],
            compat_dimensions: vec![
                CompatDimension::EnterpriseProxyAndWinHttpCerts,
                CompatDimension::I18n16LocalesAndRtl,
            ],
        }
    }

    fn register_rpc(&self, router: &mut RpcRouter) -> Result<(), RpcRegistrationError> {
        let owner = TRANSLATE_MODULE_ID;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "translate.getSettings", move |_req| {
            Ok(svc.get_ui_settings_json())
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "translate.updateSettings", move |req| {
            let settings = svc
                .update_settings_from_ui_json(&req.payload)
                .map_err(|e| RpcError::new("UPDATE_SETTINGS_FAILED", e))?;
            let mut out = settings.clone();
            if let Some(obj) = out.as_object_mut() {
                obj.insert("success".to_string(), json!(true));
                obj.insert("ok".to_string(), json!(true));
                obj.insert("settings".to_string(), settings);
            }
            Ok(out)
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "translate.multiTranslate", move |req| {
            let text = req
                .payload
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if text.trim().is_empty() {
                return Err(RpcError::new("EMPTY_INPUT", "text must not be empty"));
            }
            let engine_ids: Vec<String> = req
                .payload
                .get("engines")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let src = req
                .payload
                .get("sourceLang")
                .and_then(Value::as_str)
                .unwrap_or("auto");
            let dst = req
                .payload
                .get("targetLang")
                .and_then(Value::as_str)
                .unwrap_or("auto");
            let ui_lang = req
                .payload
                .get("uiLanguage")
                .and_then(Value::as_str)
                .unwrap_or("zh-CN");
            let record_history = req
                .payload
                .get("recordHistory")
                .and_then(Value::as_bool)
                .unwrap_or(true);

            let mut settings = svc.load_settings();
            if let Some(preset) = req
                .payload
                .get("promptPreset")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                settings.prompt_preset = preset.to_string();
            }
            let exec = match svc.engine_executor.lock() {
                Ok(g) => Arc::clone(&g),
                Err(p) => Arc::clone(&p.into_inner()),
            };
            let res = execute_multi_engine_parallel(
                text,
                &engine_ids,
                src,
                dst,
                ui_lang,
                &settings,
                exec.as_ref(),
            );

            let mut first_ok_text = String::new();
            let mut first_ok_provider = String::new();
            let mut items_json = Vec::with_capacity(res.results.len());
            for item in &res.results {
                if item.success && first_ok_text.is_empty() && !item.translated_text.trim().is_empty() {
                    first_ok_text = item.translated_text.clone();
                    first_ok_provider = item.provider_id.clone();
                }
                let err_text = if item.error_detail.is_empty() {
                    item.error_code.clone()
                } else {
                    item.error_detail.clone()
                };
                items_json.push(json!({
                    "providerId": item.provider_id,
                    "displayName": item.display_name,
                    "success": item.success,
                    "text": item.translated_text,
                    "translatedText": item.translated_text,
                    "detectedSourceLang": item.detected_source_lang,
                    "elapsedMs": item.elapsed_ms,
                    "errorCode": item.error_code,
                    "error": err_text,
                    "errorDetail": item.error_detail,
                }));
            }

            if record_history && !first_ok_text.is_empty() {
                let rec_opt = match svc.history_recorder.lock() {
                    Ok(g) => g.clone(),
                    Err(p) => p.into_inner().clone(),
                };
                if let Some(rec) = rec_opt {
                    rec(&TranslateHistoryRecord {
                        source_text: text.to_string(),
                        translated_text: first_ok_text,
                        source_lang: if res.detected_source_lang.is_empty() {
                            src.to_string()
                        } else {
                            res.detected_source_lang.clone()
                        },
                        target_lang: if res.effective_target_lang.is_empty() {
                            dst.to_string()
                        } else {
                            res.effective_target_lang.clone()
                        },
                        provider_id: first_ok_provider,
                        prompt_preset: settings.prompt_preset.clone(),
                    });
                }
            }

            Ok(json!({
                "success": res.any_success,
                "anySuccess": res.any_success,
                "detectedSourceLang": res.detected_source_lang,
                "effectiveTargetLang": res.effective_target_lang,
                "results": items_json,
            }))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "translate.resolveTargetLang", move |req| {
            let text = req
                .payload
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let src = req
                .payload
                .get("sourceLang")
                .and_then(Value::as_str)
                .unwrap_or("auto");
            let dst = req
                .payload
                .get("targetLang")
                .and_then(Value::as_str)
                .unwrap_or("auto");
            let ui_lang = req
                .payload
                .get("uiLanguage")
                .and_then(Value::as_str)
                .unwrap_or("zh-CN");
            let settings = svc.load_settings();
            let resolved = resolve_multi_engine_effective_target_language(
                &[text.to_string()],
                src,
                dst,
                &settings.target_lang,
                &settings.secondary_target_lang,
                ui_lang,
            );
            Ok(json!({ "effectiveTargetLang": resolved }))
        })?;

        router.register_fn(owner, "translate.parseVlmOcr", |req| {
            let raw = req
                .payload
                .get("rawResponse")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let width = req
                .payload
                .get("imageWidth")
                .and_then(Value::as_i64)
                .unwrap_or(1000) as i32;
            let height = req
                .payload
                .get("imageHeight")
                .and_then(Value::as_i64)
                .unwrap_or(1000) as i32;
            let parsed = parse_structured_regions_response(raw, width, height);
            serde_json::to_value(parsed)
                .map_err(|e| RpcError::new("SERIALIZE_ERROR", e.to_string()))
        })?;

        // ── todo.ai* RPC 路由 ────────────────────────────────────────────────
        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "todo.aiStatus", move |_req| {
            let settings = svc.load_settings();
            let spec = select_best_llm_profile(&settings);
            Ok(json!({
                "success": true,
                "available": spec.available,
                "providerName": spec.display_name,
                "model": spec.model,
                "unavailableReason": spec.unavailable_reason,
            }))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "todo.aiParse", move |req| {
            let text = req
                .payload
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim();
            if text.is_empty() {
                return Err(RpcError::new("EMPTY_INPUT", "Input text cannot be empty"));
            }
            let language = req
                .payload
                .get("language")
                .and_then(Value::as_str)
                .unwrap_or("zh");
            let today = req
                .payload
                .get("today")
                .and_then(Value::as_str)
                .unwrap_or_default();

            let settings = svc.load_settings();
            let spec = select_best_llm_profile(&settings);
            let exec = match svc.llm_executor.lock() {
                Ok(g) => Arc::clone(&g),
                Err(p) => Arc::clone(&p.into_inner()),
            };
            let system_prompt = format!(
                "You are a precision task planner for a desktop To Do app. Respond with STRICT JSON ONLY using schema {{\"tasks\":[...]}}. Preserve language ({language})."
            );
            let user_prompt = format!("Current date: {today}\nUser input:\n{text}");
            let llm = exec.complete(&spec, &system_prompt, &user_prompt);
            if !llm.success {
                return Ok(json!({
                    "success": false,
                    "errorCode": llm.error_code,
                    "error": llm.error_message,
                    "providerName": llm.provider_name,
                    "model": llm.model_used,
                    "elapsedMs": llm.elapsed_ms,
                }));
            }
            match parse_todo_ai_parse_response(&llm.raw_text) {
                Ok(drafts) => Ok(json!({
                    "success": true,
                    "tasks": drafts,
                    "providerName": llm.provider_name,
                    "model": llm.model_used,
                    "elapsedMs": llm.elapsed_ms,
                })),
                Err(err) => Ok(json!({
                    "success": false,
                    "errorCode": "PARSE_FAILED",
                    "error": err,
                    "providerName": llm.provider_name,
                    "model": llm.model_used,
                    "elapsedMs": llm.elapsed_ms,
                })),
            }
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "todo.aiBreakdown", move |req| {
            let title = req
                .payload
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim();
            if title.is_empty() {
                return Err(RpcError::new("EMPTY_INPUT", "Task title cannot be empty"));
            }
            let note = req
                .payload
                .get("note")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim();
            let language = req
                .payload
                .get("language")
                .and_then(Value::as_str)
                .unwrap_or("zh");

            let settings = svc.load_settings();
            let spec = select_best_llm_profile(&settings);
            let exec = match svc.llm_executor.lock() {
                Ok(g) => Arc::clone(&g),
                Err(p) => Arc::clone(&p.into_inner()),
            };
            let system_prompt = format!(
                "You are a precision execution planner. Respond with STRICT JSON ONLY: {{\"steps\":[...]}}. Language: {language}."
            );
            let user_prompt = if note.is_empty() {
                format!("Task: {title}")
            } else {
                format!("Task: {title}\nNote: {note}")
            };
            let llm = exec.complete(&spec, &system_prompt, &user_prompt);
            if !llm.success {
                return Ok(json!({
                    "success": false,
                    "errorCode": llm.error_code,
                    "error": llm.error_message,
                    "providerName": llm.provider_name,
                    "model": llm.model_used,
                    "elapsedMs": llm.elapsed_ms,
                }));
            }
            match parse_todo_ai_breakdown_response(&llm.raw_text) {
                Ok(steps) => Ok(json!({
                    "success": true,
                    "steps": steps,
                    "providerName": llm.provider_name,
                    "model": llm.model_used,
                    "elapsedMs": llm.elapsed_ms,
                })),
                Err(err) => Ok(json!({
                    "success": false,
                    "errorCode": "PARSE_FAILED",
                    "error": err,
                    "providerName": llm.provider_name,
                    "model": llm.model_used,
                    "elapsedMs": llm.elapsed_ms,
                })),
            }
        })?;

        Ok(())
    }

    fn on_activate(&self) -> Result<(), String> {
        t3k_info!("[INFO] t3k-translate 模块已按需惰性激活");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_settings_preserves_free_auto_converts_timeout_sec_and_wraps_settings() {
        let store = Arc::new(ConfigStore::new());
        let svc = Arc::new(TranslateService::new(Arc::clone(&store)));
        let mut reg = t3k_extension_sdk::ModuleRegistry::new();
        reg.register(Box::new(TranslateFeatureModule::new(Arc::clone(&svc))))
            .unwrap();

        let resp = reg.dispatch_rpc(&t3k_extension_sdk::RpcRequest {
            method: "translate.updateSettings".to_string(),
            trace_id: "tr-upd-1".to_string(),
            payload: json!({
                "activeProfileId": "",
                "provider": "free_auto",
                "freePrimary": "google",
                "timeoutSec": 25,
                "promptPreset": "academic"
            }),
        });
        assert!(resp.ok);
        let data = resp.data.unwrap();
        assert_eq!(data["success"], json!(true));
        assert_eq!(data["settings"]["provider"], json!("free_auto"));
        assert_eq!(data["settings"]["freePrimary"], json!("google"));
        assert_eq!(data["settings"]["timeoutMs"], json!(25_000));
        assert_eq!(data["settings"]["timeoutSec"], json!(25));
        assert_eq!(data["settings"]["promptPreset"], json!("academic"));
        assert_eq!(store.get_value("/translate/provider"), Some(json!("free_auto")));
        assert_eq!(store.get_value("/translate/timeoutMs"), Some(json!(25_000)));
    }
}
