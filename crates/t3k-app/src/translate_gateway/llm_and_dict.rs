use super::*;

/// 真实 WinHTTP 通用 LLM 补全执行器（支持 OpenAI Compatible / Claude / Gemini / Ollama 及 SSE 流式）。
pub struct WinHttpLlmExecutor {
    config: Arc<ConfigStore>,
    compliance: Option<Arc<ComplianceGuard>>,
    use_streaming: bool,
}

impl WinHttpLlmExecutor {
    pub fn new(config: Arc<ConfigStore>, compliance: Option<Arc<ComplianceGuard>>) -> Self {
        Self {
            config,
            compliance,
            use_streaming: true,
        }
    }

    pub fn with_streaming(mut self, streaming: bool) -> Self {
        self.use_streaming = streaming;
        self
    }
}

impl LlmCompletionExecutor for WinHttpLlmExecutor {
    fn complete(
        &self,
        spec: &LlmEndpointSpec,
        system_prompt: &str,
        user_prompt: &str,
    ) -> LlmCompletionResult {
        let started = Instant::now();
        if !spec.available {
            return LlmCompletionResult {
                error_code: "LLM_NOT_CONFIGURED".to_string(),
                error_message: spec.unavailable_reason.clone(),
                ..Default::default()
            };
        }

        let secrets = [spec.api_key.as_str()];
        let req = build_llm_completion_request(spec, system_prompt, user_prompt, self.use_streaming);
        if is_airgap_blocked_for_url(&self.config, self.compliance.as_deref(), &req.url) {
            if let Some(ref c) = self.compliance {
                c.record_audit("llm.complete", &req.url, "E_AIRGAP_BLOCKED", "L0");
            }
            return LlmCompletionResult {
                model_used: spec.model.clone(),
                provider_name: spec.display_name.clone(),
                error_code: "E_AIRGAP_BLOCKED".to_string(),
                error_message: "airgap mode blocks outbound LLM request".to_string(),
                elapsed_ms: started.elapsed().as_millis() as u32,
                ..Default::default()
            };
        }
        if let Err(err) = parse_safe_endpoint_url(&req.url, true) {
            return llm_err(spec, "invalid_endpoint", err, started);
        }

        let effective_kind = if spec.is_claude {
            LlmEndpointKind::Claude
        } else {
            spec.endpoint_kind
        };
        let header_refs: Vec<(&str, &str)> = req
            .headers
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let body_bytes = req.body.to_string().into_bytes();
        let opts = HttpRequestOptions {
            timeout_ms: spec.timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
            user_agent: Some(API_CLIENT_USER_AGENT.to_string()),
            proxy_url: configured_proxy_url(&self.config),
            ..Default::default()
        };

        if self.use_streaming {
            let mut raw_lines = Vec::new();
            let sse_res = http_post_sse_stream(&req.url, &header_refs, &body_bytes, &opts, |line| {
                raw_lines.push(line.to_string());
                Ok(())
            });
            match sse_res {
                Ok(outcome) => {
                    if !(200..300).contains(&outcome.status_code) {
                        let detail = redact_sensitive_text(
                            outcome.error_body.as_deref().unwrap_or("llm_http_error"),
                            &secrets,
                        );
                        return llm_err(spec, map_http_status_to_error_code(outcome.status_code), detail, started);
                    }
                    let joined = raw_lines.join("\n");
                    let raw_text = match effective_kind {
                        LlmEndpointKind::OpenAiCompatible => {
                            let s = accumulate_openai_sse_stream(&joined);
                            if s.is_empty() { parse_openai_single_response(&joined).unwrap_or_default() } else { s }
                        }
                        LlmEndpointKind::Claude => {
                            let s = accumulate_claude_sse_stream(&joined);
                            if s.is_empty() { parse_claude_single_response(&joined).unwrap_or_default() } else { s }
                        }
                        LlmEndpointKind::Gemini => {
                            let s = accumulate_gemini_sse_stream(&joined);
                            if s.is_empty() { parse_gemini_response(&joined).unwrap_or_default() } else { s }
                        }
                        LlmEndpointKind::Ollama => {
                            let s = accumulate_ollama_ndjson_stream(&joined);
                            if s.is_empty() { parse_ollama_response(&joined).unwrap_or_default() } else { s }
                        }
                    };
                    if raw_text.trim().is_empty() {
                        return llm_err(spec, "invalid_response", "LLM returned empty stream", started);
                    }
                    return LlmCompletionResult {
                        success: true,
                        raw_text,
                        model_used: spec.model.clone(),
                        provider_name: spec.display_name.clone(),
                        elapsed_ms: started.elapsed().as_millis() as u32,
                        ..Default::default()
                    };
                }
                Err(err) => return llm_err(spec, "network", redact_sensitive_text(&err, &secrets), started),
            }
        }

        match http_request_with_options("POST", &req.url, &header_refs, Some(&body_bytes), &opts) {
            Ok(resp) => {
                let body_str = String::from_utf8_lossy(&resp.body);
                if !(200..300).contains(&resp.status_code) {
                    return llm_err(
                        spec,
                        map_http_status_to_error_code(resp.status_code),
                        redact_sensitive_text(&body_str, &secrets),
                        started,
                    );
                }
                match extract_llm_completion_text(effective_kind, &body_str, false) {
                    Ok(raw_text) => LlmCompletionResult {
                        success: true,
                        raw_text,
                        model_used: spec.model.clone(),
                        provider_name: spec.display_name.clone(),
                        elapsed_ms: started.elapsed().as_millis() as u32,
                        ..Default::default()
                    },
                    Err(err) => llm_err(spec, "invalid_response", err, started),
                }
            }
            Err(err) => llm_err(spec, "network", redact_sensitive_text(&err, &secrets), started),
        }
    }
}

// ── 词典查词真实 WinHTTP 调用 + LLM 兜底 ──────────────────────────────────────

/// 执行英文单词查词（优先 Free Dictionary API；未命中且已配置可用 LLM 时走简洁 JSON 兜底）。
pub fn execute_dictionary_lookup(
    config: &Arc<ConfigStore>,
    compliance: Option<&ComplianceGuard>,
    word: &str,
    endpoint_override: Option<&str>,
    timeout_ms: i32,
) -> WordLookupResult {
    let cleaned = word.trim();
    if !is_lookup_eligible_word(cleaned) {
        return WordLookupResult {
            success: false,
            is_word: false,
            word: cleaned.to_string(),
            error: "not_a_word".to_string(),
            ..Default::default()
        };
    }

    let url = build_free_dictionary_url(cleaned, endpoint_override);
    if is_airgap_blocked_for_url(config, compliance, &url) {
        if let Some(c) = compliance {
            c.record_audit("translate.lookupWord", &url, "E_AIRGAP_BLOCKED", "L0");
        }
        return WordLookupResult {
            success: false,
            is_word: true,
            word: cleaned.to_string(),
            error: "E_AIRGAP_BLOCKED".to_string(),
            ..Default::default()
        };
    }
    if let Err(err) = parse_safe_endpoint_url(&url, true) {
        return WordLookupResult {
            success: false,
            is_word: true,
            word: cleaned.to_string(),
            source: "dictionaryapi".to_string(),
            error: format!("invalid_endpoint: {err}"),
            ..Default::default()
        };
    }

    let opts = HttpRequestOptions {
        timeout_ms: timeout_ms.clamp(1_500, 30_000),
        user_agent: Some(API_CLIENT_USER_AGENT.to_string()),
        proxy_url: configured_proxy_url(config),
        ..Default::default()
    };
    let http_err = match http_request_with_options(
        "GET",
        &url,
        &[("Accept", "application/json")],
        None,
        &opts,
    ) {
        Ok(resp) if (200..300).contains(&resp.status_code) => {
            let body = String::from_utf8_lossy(&resp.body);
            let parsed = parse_free_dictionary_api_json(cleaned, &body);
            if parsed.success {
                return parsed;
            }
            parsed.error
        }
        Ok(resp) => format!("http_{}", resp.status_code),
        Err(err) => redact_sensitive_text(&err, &[]),
    };

    // LLM 简洁 JSON 兜底
    let settings = load_settings_from_store(config);
    let spec = select_best_llm_profile(&settings);
    if spec.available && !is_airgap_blocked_for_url(config, compliance, &spec.full_url) {
        let llm_exec = WinHttpLlmExecutor::new(Arc::clone(config), None).with_streaming(false);
        let prompt = build_dictionary_ai_fallback_prompt(cleaned);
        let llm = llm_exec.complete(&spec, "You are an English dictionary API.", &prompt);
        if llm.success {
            let fallback = parse_dictionary_ai_fallback_json(cleaned, &llm.raw_text);
            if fallback.success {
                return fallback;
            }
        }
    }

    WordLookupResult {
        success: false,
        is_word: true,
        word: cleaned.to_string(),
        source: "dictionaryapi".to_string(),
        error: if http_err.is_empty() {
            "no_definitions".to_string()
        } else {
            http_err
        },
        ..Default::default()
    }
}

