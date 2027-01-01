use std::collections::VecDeque;
use std::sync::atomic::AtomicI64;

use super::*;

const EDGE_COOLDOWN_SECS: i64 = 300;
const TRANSLATE_CACHE_MAX_ENTRIES: usize = 128;
const TRANSLATE_CACHE_TTL_SECS: i64 = 120;
const TRANSIENT_MAX_RETRY_ATTEMPTS: usize = 3;
const MAX_BATCH_BISECT_DEPTH: usize = 4;

fn is_transient_http_status(status: u16) -> bool {
    status == 429 || status == 408 || (500..=599).contains(&status)
}

fn is_transient_error_code(code: &str) -> bool {
    matches!(
        code,
        "network" | "timeout" | "rate_limited" | "server_error" | "service_unavailable"
    )
}

fn retry_backoff_ms(attempt_idx: usize, url: &str) -> u64 {
    if is_loopback_http_url(url) {
        return if attempt_idx == 0 { 25 } else { 50 };
    }
    match attempt_idx {
        0 => 300,
        1 => 700,
        _ => 1_200,
    }
}

/// 按换行符尽量从中间二分拆分多行批文本，供超时/批超限递归降级。
fn split_multiline_in_half(text: &str) -> Option<(String, String)> {
    let lines: Vec<&str> = text.split('\n').collect();
    if lines.len() < 2 {
        return None;
    }
    let mid = lines.len() / 2;
    Some((lines[..mid].join("\n"), lines[mid..].join("\n")))
}

#[derive(Debug, Clone)]
struct CachedTranslationEntry {
    key: String,
    result: SingleEngineTranslateResult,
    expires_at_unix: i64,
}

#[derive(Debug, Clone)]
struct EdgeSessionCache {
    origin: String,
    creds: BingTranslatorCreds,
    cookie_header: String,
    expires_at_unix: i64,
    req_seq: u32,
}

/// 真实 WinHTTP 多源单引擎翻译执行器（支持全部 16+ 翻译引擎、Edge 8 分钟缓存、300s 限流冷却与短期 LRU 译文缓存）。
pub struct WinHttpSingleEngineExecutor {
    config: Arc<ConfigStore>,
    compliance: Option<Arc<ComplianceGuard>>,
    edge_cache: Mutex<Option<EdgeSessionCache>>,
    edge_cooldown_until_unix: AtomicI64,
    edge_origins_override: Mutex<Option<Vec<String>>>,
    google_free_url_override: Mutex<Option<String>>,
    result_cache: Mutex<VecDeque<CachedTranslationEntry>>,
    use_streaming: bool,
}

impl WinHttpSingleEngineExecutor {
    pub fn new(config: Arc<ConfigStore>, compliance: Option<Arc<ComplianceGuard>>) -> Self {
        Self {
            config,
            compliance,
            edge_cache: Mutex::new(None),
            edge_cooldown_until_unix: AtomicI64::new(0),
            edge_origins_override: Mutex::new(None),
            google_free_url_override: Mutex::new(None),
            result_cache: Mutex::new(VecDeque::new()),
            use_streaming: true,
        }
    }

    pub fn set_streaming(&mut self, streaming: bool) {
        self.use_streaming = streaming;
    }

    /// 供测试注入本地 loopback Edge mock origin（例如 `["http://127.0.0.1:PORT"]`）。
    pub fn set_edge_origins_override(&self, origins: Option<Vec<String>>) {
        let mut g = self.edge_origins_override.lock().unwrap_or_else(|p| p.into_inner());
        *g = origins;
    }

    /// 供测试注入本地 loopback Google Free mock URL。
    pub fn set_google_free_url_override(&self, url: Option<String>) {
        let mut g = self
            .google_free_url_override
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        *g = url;
    }

    pub fn clear_edge_cache(&self) {
        let mut g = self.edge_cache.lock().unwrap_or_else(|p| p.into_inner());
        *g = None;
    }

    pub fn clear_edge_cooldown(&self) {
        self.edge_cooldown_until_unix.store(0, Ordering::Release);
    }

    pub fn is_edge_in_cooldown(&self) -> bool {
        let until = self.edge_cooldown_until_unix.load(Ordering::Acquire);
        until > 0 && unix_now_seconds() < until
    }

    fn engage_edge_cooldown(&self) {
        // 环回 mock 测试时不拉长等待，但非 mock 真实 Edge 遇到 401/403/429 时立即冷却 300s
        let has_override = self
            .edge_origins_override
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_some();
        if !has_override {
            self.edge_cooldown_until_unix
                .store(unix_now_seconds() + EDGE_COOLDOWN_SECS, Ordering::Release);
        }
    }

    fn lookup_cached_translation(
        &self,
        cache_key: &str,
    ) -> Option<SingleEngineTranslateResult> {
        let now = unix_now_seconds();
        let mut guard = self.result_cache.lock().unwrap_or_else(|p| p.into_inner());
        guard.retain(|entry| entry.expires_at_unix > now);
        let pos = guard.iter().position(|e| e.key == cache_key)?;
        let entry = guard.remove(pos)?;
        let res = entry.result.clone();
        guard.push_back(entry);
        Some(res)
    }

    fn store_cached_translation(&self, cache_key: String, result: &SingleEngineTranslateResult) {
        if !result.success || result.translated_text.is_empty() {
            return;
        }
        let now = unix_now_seconds();
        let mut guard = self.result_cache.lock().unwrap_or_else(|p| p.into_inner());
        guard.retain(|e| e.expires_at_unix > now && e.key != cache_key);
        while guard.len() >= TRANSLATE_CACHE_MAX_ENTRIES {
            guard.pop_front();
        }
        guard.push_back(CachedTranslationEntry {
            key: cache_key,
            result: result.clone(),
            expires_at_unix: now + TRANSLATE_CACHE_TTL_SECS,
        });
    }

    fn build_http_options(&self, timeout_ms: i32, user_agent: &str) -> HttpRequestOptions {
        HttpRequestOptions {
            timeout_ms: timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
            user_agent: Some(user_agent.to_string()),
            proxy_url: configured_proxy_url(&self.config),
            ..Default::default()
        }
    }

    fn send_provider_http(
        &self,
        req: &ProviderHttpRequest,
        user_agent: &str,
        secrets: &[&str],
    ) -> Result<HttpFullResponse, (String, String)> {
        if is_airgap_blocked_for_url(&self.config, self.compliance.as_deref(), &req.url) {
            if let Some(ref c) = self.compliance {
                c.record_audit("translate.http", &req.url, "E_AIRGAP_BLOCKED", "L0");
            }
            return Err((
                "airgap_blocked".to_string(),
                "E_AIRGAP_BLOCKED: outbound translation blocked by airgap mode".to_string(),
            ));
        }
        parse_safe_endpoint_url(&req.url, true)
            .map_err(|e| ("invalid_endpoint".to_string(), e))?;

        let header_refs: Vec<(&str, &str)> = req
            .headers
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let body_opt = if req.body.is_empty() {
            None
        } else {
            Some(req.body.as_bytes())
        };
        let opts = self.build_http_options(req.timeout_ms, user_agent);
        http_request_with_options(&req.method, &req.url, &header_refs, body_opt, &opts).map_err(|e| {
            let safe = redact_sensitive_text(&e, secrets);
            t3k_warn!("[WARN] 翻译 WinHTTP 请求失败: {safe}");
            ("network".to_string(), safe)
        })
    }

    /// 带 5xx / 429 / 网络超时指数退避重试的同步请求（绝不对 400/401/403/airgap 重试）。
    fn send_provider_http_with_retry(
        &self,
        req: &ProviderHttpRequest,
        user_agent: &str,
        secrets: &[&str],
    ) -> Result<HttpFullResponse, (String, String)> {
        let mut last_err = ("network".to_string(), "request failed".to_string());
        for attempt in 0..TRANSIENT_MAX_RETRY_ATTEMPTS {
            match self.send_provider_http(req, user_agent, secrets) {
                Ok(resp) => {
                    if is_transient_http_status(resp.status_code)
                        && attempt + 1 < TRANSIENT_MAX_RETRY_ATTEMPTS
                    {
                        std::thread::sleep(std::time::Duration::from_millis(retry_backoff_ms(
                            attempt, &req.url,
                        )));
                        continue;
                    }
                    return Ok(resp);
                }
                Err((code, detail)) => {
                    let retryable = is_transient_error_code(&code);
                    last_err = (code, detail);
                    if !retryable || attempt + 1 >= TRANSIENT_MAX_RETRY_ATTEMPTS {
                        return Err(last_err);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(retry_backoff_ms(
                        attempt, &req.url,
                    )));
                }
            }
        }
        Err(last_err)
    }

    fn acquire_edge_session(&self, timeout_ms: i32) -> Result<EdgeSessionCache, (String, String)> {
        let now = unix_now_seconds();
        {
            let mut g = self.edge_cache.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(ref mut cached) = *g
                && now < cached.expires_at_unix
            {
                cached.req_seq = cached.req_seq.saturating_add(1);
                return Ok(cached.clone());
            }
        }

        let origins = {
            let ov = self
                .edge_origins_override
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            ov.clone().unwrap_or_else(|| {
                vec![
                    "https://cn.bing.com".to_string(),
                    "https://www.bing.com".to_string(),
                ]
            })
        };

        let mut last_err = ("network".to_string(), "no edge origins available".to_string());
        for origin in origins {
            let clean_origin = origin.trim_end_matches('/');
            let page_url = format!("{clean_origin}/translator");
            if is_airgap_blocked_for_url(&self.config, self.compliance.as_deref(), &page_url) {
                return Err((
                    "airgap_blocked".to_string(),
                    "E_AIRGAP_BLOCKED: Edge translator blocked by airgap mode".to_string(),
                ));
            }
            if let Err(e) = parse_safe_endpoint_url(&page_url, true) {
                last_err = ("invalid_endpoint".to_string(), e);
                continue;
            }
            let opts = self.build_http_options(timeout_ms, BROWSER_USER_AGENT);
            let resp = match http_request_with_options(
                "GET",
                &page_url,
                &[
                    (
                        "Accept",
                        "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
                    ),
                    ("Accept-Language", "zh-CN,zh;q=0.9,en;q=0.8"),
                ],
                None,
                &opts,
            ) {
                Ok(r) => r,
                Err(e) => {
                    last_err = ("network".to_string(), redact_sensitive_text(&e, &[]));
                    continue;
                }
            };

            if !(200..300).contains(&resp.status_code) {
                last_err = (
                    map_http_status_to_error_code(resp.status_code).to_string(),
                    format!("edge_page_http_{}", resp.status_code),
                );
                continue;
            }

            let html = String::from_utf8_lossy(&resp.body);
            let Some(creds) = parse_bing_translator_credentials(&html) else {
                last_err = (
                    "invalid_response".to_string(),
                    "edge_creds_parse_failed".to_string(),
                );
                continue;
            };
            let cookie_header = merge_cookie_header("", &resp.set_cookies);
            let fresh = EdgeSessionCache {
                origin: clean_origin.to_string(),
                creds,
                cookie_header,
                expires_at_unix: unix_now_seconds() + EDGE_TOKEN_CACHE_TTL_SECS as i64,
                req_seq: 1,
            };
            let mut g = self.edge_cache.lock().unwrap_or_else(|p| p.into_inner());
            *g = Some(fresh.clone());
            return Ok(fresh);
        }

        Err(last_err)
    }

    fn execute_edge_free(
        &self,
        display_name: &str,
        text: &str,
        source_lang: &str,
        target_lang: &str,
        timeout_ms: i32,
    ) -> SingleEngineTranslateResult {
        let started = Instant::now();
        if self.is_edge_in_cooldown() {
            return tr_err(
                PROVIDER_EDGE_FREE,
                display_name,
                "rate_limited",
                "edge_cooldown_active_300s",
                started,
            );
        }
        let chunks = split_long_text_into_chunks(text, EDGE_MAX_CHUNK_CHARS);
        let mut translated_parts = Vec::with_capacity(chunks.len());
        let mut detected = String::new();

        for chunk in chunks {
            let mut chunk_ok = None;
            let mut last_err = ("network".to_string(), "edge_failed".to_string());

            for attempt in 0..2 {
                let session = match self.acquire_edge_session(timeout_ms) {
                    Ok(s) => s,
                    Err(e) => {
                        last_err = e;
                        if last_err.0 == "airgap_blocked" {
                            break;
                        }
                        continue;
                    }
                };

                let req = build_edge_translate_request(
                    &session.origin,
                    &session.creds,
                    session.req_seq,
                    &session.cookie_header,
                    &chunk,
                    source_lang,
                    target_lang,
                    timeout_ms.min(6_000),
                );
                let resp = match self.send_provider_http(&req, BROWSER_USER_AGENT, &[]) {
                    Ok(r) => r,
                    Err(e) => {
                        last_err = e;
                        if last_err.0 == "airgap_blocked" {
                            break;
                        }
                        continue;
                    }
                };

                if !resp.set_cookies.is_empty() {
                    let mut g = self.edge_cache.lock().unwrap_or_else(|p| p.into_inner());
                    if let Some(ref mut cached) = *g
                        && cached.origin == session.origin
                    {
                        cached.cookie_header =
                            merge_cookie_header(&cached.cookie_header, &resp.set_cookies);
                    }
                }

                if resp.status_code == 401 || resp.status_code == 403 || resp.status_code == 429 {
                    self.clear_edge_cache();
                    let err_code = if resp.status_code == 429 {
                        "rate_limited"
                    } else {
                        "auth_failed"
                    };
                    last_err = (
                        err_code.to_string(),
                        format!("bing_http_{}", resp.status_code),
                    );
                    if attempt == 0 && resp.status_code != 429 {
                        continue;
                    }
                    self.engage_edge_cooldown();
                    break;
                }
                if !(200..300).contains(&resp.status_code) {
                    last_err = (
                        map_http_status_to_error_code(resp.status_code).to_string(),
                        format!("bing_http_{}", resp.status_code),
                    );
                    break;
                }

                let body_str = String::from_utf8_lossy(&resp.body);
                match parse_edge_translate_response(&body_str, 1) {
                    EdgeParseOutcome::Ok {
                        translations,
                        detected_lang,
                    } => {
                        if detected.is_empty() && !detected_lang.is_empty() {
                            detected = detected_lang;
                        }
                        chunk_ok = translations.into_iter().next();
                        break;
                    }
                    EdgeParseOutcome::TokenExpired => {
                        self.clear_edge_cache();
                        last_err = (
                            "auth_failed".to_string(),
                            "bing_token_expired_205".to_string(),
                        );
                        if attempt == 0 {
                            continue;
                        }
                    }
                    EdgeParseOutcome::Invalid(reason) => {
                        last_err = ("invalid_response".to_string(), reason);
                        break;
                    }
                }
            }

            match chunk_ok {
                Some(part) => translated_parts.push(part),
                None => return tr_err(PROVIDER_EDGE_FREE, display_name, last_err.0, last_err.1, started),
            }
        }

        SingleEngineTranslateResult {
            provider_id: PROVIDER_EDGE_FREE.to_string(),
            display_name: display_name.to_string(),
            success: true,
            translated_text: translated_parts.join(""),
            detected_source_lang: detected,
            elapsed_ms: started.elapsed().as_millis() as u32,
            ..Default::default()
        }
    }

    fn execute_google_free(
        &self,
        display_name: &str,
        text: &str,
        source_lang: &str,
        target_lang: &str,
        timeout_ms: i32,
    ) -> SingleEngineTranslateResult {
        let started = Instant::now();
        let override_url = self
            .google_free_url_override
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();

        let chunks = split_long_text_into_chunks(text, GOOGLE_FREE_MAX_CHUNK_CHARS);
        let translate_chunk = |chunk_text: &str| -> Result<(String, String), (String, String)> {
            let req = build_google_free_request(
                override_url.as_deref(),
                chunk_text,
                source_lang,
                target_lang,
                timeout_ms.min(8_000),
            );
            let resp = self.send_provider_http(&req, BROWSER_USER_AGENT, &[])?;
            if !(200..300).contains(&resp.status_code) {
                return Err((
                    map_http_status_to_error_code(resp.status_code).to_string(),
                    format!("google_free_http_{}", resp.status_code),
                ));
            }
            let body_str = String::from_utf8_lossy(&resp.body);
            parse_google_translate_response(&body_str)
                .map_err(|e| ("invalid_response".to_string(), e))
        };

        if chunks.len() > 1 {
            let seg_refs: Vec<&str> = chunks.iter().map(String::as_str).collect();
            let joined = join_google_sentinel_segments(&seg_refs);
            if joined.chars().count() <= GOOGLE_FREE_MAX_CHUNK_CHARS
                && let Ok((merged_out, det)) = translate_chunk(&joined)
            {
                let split_parts = split_google_sentinel_parts(&merged_out);
                if split_parts.len() == chunks.len() {
                    return SingleEngineTranslateResult {
                        provider_id: PROVIDER_GOOGLE_FREE.to_string(),
                        display_name: display_name.to_string(),
                        success: true,
                        translated_text: split_parts.join("\n"),
                        detected_source_lang: det,
                        elapsed_ms: started.elapsed().as_millis() as u32,
                        ..Default::default()
                    };
                }
            }
        }

        let mut out_parts = Vec::with_capacity(chunks.len());
        let mut detected = String::new();
        for chunk in chunks {
            match translate_chunk(&chunk) {
                Ok((t, det)) => {
                    if detected.is_empty() && !det.is_empty() {
                        detected = det;
                    }
                    out_parts.push(t);
                }
                Err((code, detail)) => {
                    return tr_err(PROVIDER_GOOGLE_FREE, display_name, code, detail, started);
                }
            }
        }

        SingleEngineTranslateResult {
            provider_id: PROVIDER_GOOGLE_FREE.to_string(),
            display_name: display_name.to_string(),
            success: true,
            translated_text: out_parts.join(""),
            detected_source_lang: detected,
            elapsed_ms: started.elapsed().as_millis() as u32,
            ..Default::default()
        }
    }

    fn execute_llm_translation(
        &self,
        target: ResolvedEngineTarget<'_>,
        text: &str,
        source_lang: &str,
        target_lang: &str,
        settings: &TranslationSettings,
    ) -> SingleEngineTranslateResult {
        let ResolvedEngineTarget {
            engine_id: provider_id,
            display_name,
            kind,
            profile,
        } = target;
        let started = Instant::now();
        let target_human = to_human_language_name(target_lang);
        let src_canon = canonicalize_language_code(source_lang);
        let source_human = if src_canon == "auto" {
            String::new()
        } else {
            to_human_language_name(&src_canon)
        };
        let system_prompt = build_ai_system_prompt(settings, &target_human, &source_human, false);
        let api_key = profile.api_key.trim();
        let secrets = [api_key];

        let max_chunk = if kind == PROVIDER_OLLAMA { 2_800 } else { 4_000 };
        let chunks = split_long_text_into_chunks(text, max_chunk);
        let mut translated_chunks = Vec::with_capacity(chunks.len());

        for chunk in chunks {
            let chunk_res = self.execute_llm_chunk_with_bisect(
                kind,
                profile,
                &system_prompt,
                &chunk,
                settings.timeout_ms,
                &secrets,
                0,
            );
            match chunk_res {
                Ok(t) => translated_chunks.push(t),
                Err((code, detail)) => {
                    return tr_err(
                        provider_id,
                        display_name,
                        code,
                        redact_sensitive_text(&detail, &secrets),
                        started,
                    );
                }
            }
        }

        SingleEngineTranslateResult {
            provider_id: provider_id.to_string(),
            display_name: display_name.to_string(),
            success: true,
            translated_text: translated_chunks.join("\n"),
            detected_source_lang: if src_canon != "auto" {
                src_canon
            } else {
                detect_dominant_source_lang(&[text.to_string()])
            },
            elapsed_ms: started.elapsed().as_millis() as u32,
            ..Default::default()
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_llm_chunk_with_bisect(
        &self,
        kind: &str,
        profile: &TranslationProfile,
        system_prompt: &str,
        chunk: &str,
        timeout_ms: i32,
        secrets: &[&str],
        depth: usize,
    ) -> Result<String, (String, String)> {
        match self.execute_single_llm_chunk(kind, profile, system_prompt, chunk, timeout_ms, secrets)
        {
            Ok(out) => Ok(out),
            Err((code, detail)) => {
                if depth < MAX_BATCH_BISECT_DEPTH
                    && (is_transient_error_code(&code)
                        || code == "payload_too_large"
                        || code == "invalid_response")
                    && let Some((left, right)) = split_multiline_in_half(chunk)
                {
                    let l = self.execute_llm_chunk_with_bisect(
                        kind,
                        profile,
                        system_prompt,
                        &left,
                        timeout_ms,
                        secrets,
                        depth + 1,
                    )?;
                    let r = self.execute_llm_chunk_with_bisect(
                        kind,
                        profile,
                        system_prompt,
                        &right,
                        timeout_ms,
                        secrets,
                        depth + 1,
                    )?;
                    return Ok(format!("{l}\n{r}"));
                }
                Err((code, detail))
            }
        }
    }

    fn execute_single_llm_chunk(
        &self,
        kind: &str,
        profile: &TranslationProfile,
        system_prompt: &str,
        chunk: &str,
        timeout_ms: i32,
        secrets: &[&str],
    ) -> Result<String, (String, String)> {
        let stream = self.use_streaming;
        let is_index = kind == PROVIDER_INDEX_TRANSLATE;
        let ua = if is_index {
            INDEX_TRANSLATE_USER_AGENT
        } else {
            API_CLIENT_USER_AGENT
        };

        let (req, llm_kind) = match kind {
            PROVIDER_CLAUDE => {
                let raw_url = if profile.base_url.trim().is_empty() {
                    t3k_translate::constants::DEFAULT_CLAUDE_BASE_URL
                } else {
                    profile.base_url.trim()
                };
                let full_url = normalize_claude_messages_url(raw_url).ok_or_else(|| {
                    (
                        "invalid_endpoint".to_string(),
                        "Invalid Claude endpoint URL".to_string(),
                    )
                })?;
                if profile.api_key.trim().is_empty() && !is_loopback_http_url(&full_url) {
                    return Err((
                        "missing_api_key".to_string(),
                        "Claude API key is required".to_string(),
                    ));
                }
                let model = if profile.model.trim().is_empty() {
                    t3k_translate::constants::DEFAULT_CLAUDE_MODEL.to_string()
                } else {
                    profile.model.trim().to_string()
                };
                let mut headers = vec![
                    (
                        "Content-Type".to_string(),
                        "application/json; charset=utf-8".to_string(),
                    ),
                    ("anthropic-version".to_string(), "2023-06-01".to_string()),
                    (
                        "Accept".to_string(),
                        if stream {
                            "text/event-stream".to_string()
                        } else {
                            "application/json".to_string()
                        },
                    ),
                ];
                if !profile.api_key.trim().is_empty() {
                    headers.push(("x-api-key".to_string(), profile.api_key.trim().to_string()));
                }
                let body = json!({
                    "model": model,
                    "max_tokens": 4096,
                    "temperature": 0.1,
                    "stream": stream,
                    "system": system_prompt,
                    "messages": [{ "role": "user", "content": chunk }],
                });
                (
                    ProviderHttpRequest {
                        method: "POST".to_string(),
                        url: full_url,
                        headers,
                        body: body.to_string(),
                        timeout_ms,
                    },
                    LlmEndpointKind::Claude,
                )
            }
            PROVIDER_GEMINI => {
                let req = build_gemini_translate_request(
                    &profile.base_url,
                    &profile.model,
                    &profile.api_key,
                    system_prompt,
                    chunk,
                    stream,
                    timeout_ms,
                )?;
                (req, LlmEndpointKind::Gemini)
            }
            PROVIDER_OLLAMA => {
                let (req, is_oai) = build_ollama_translate_request(
                    &profile.base_url,
                    &profile.model,
                    &profile.api_key,
                    system_prompt,
                    chunk,
                    stream,
                    timeout_ms,
                )?;
                (
                    req,
                    if is_oai {
                        LlmEndpointKind::OpenAiCompatible
                    } else {
                        LlmEndpointKind::Ollama
                    },
                )
            }
            _ => {
                let raw_url = if is_index {
                    INDEX_TRANSLATE_BASE_URL
                } else if profile.base_url.trim().is_empty() {
                    DEFAULT_OPENAI_BASE_URL
                } else {
                    profile.base_url.trim()
                };
                let full_url = normalize_openai_chat_url(raw_url).ok_or_else(|| {
                    (
                        "invalid_endpoint".to_string(),
                        "Invalid OpenAI-compatible base URL".to_string(),
                    )
                })?;
                let keyless = is_index || is_keyless_public_openai_url(&full_url);
                if profile.api_key.trim().is_empty()
                    && !keyless
                    && !is_loopback_http_url(&full_url)
                {
                    return Err((
                        "missing_api_key".to_string(),
                        "OpenAI API key is required".to_string(),
                    ));
                }
                let model = if profile.model.trim().is_empty() {
                    if keyless {
                        INDEX_TRANSLATE_DEFAULT_MODEL
                    } else {
                        DEFAULT_OPENAI_MODEL
                    }
                } else {
                    profile.model.trim()
                };
                let mut headers = vec![
                    (
                        "Content-Type".to_string(),
                        "application/json; charset=utf-8".to_string(),
                    ),
                    (
                        "Accept".to_string(),
                        if stream {
                            "text/event-stream".to_string()
                        } else {
                            "application/json".to_string()
                        },
                    ),
                ];
                if !keyless && !profile.api_key.trim().is_empty() {
                    headers.push((
                        "Authorization".to_string(),
                        format!("Bearer {}", profile.api_key.trim()),
                    ));
                }
                let mut body = json!({
                    "model": model,
                    "temperature": if keyless { 0.0 } else { 0.1 },
                    "stream": stream,
                    "messages": [
                        { "role": "system", "content": system_prompt },
                        { "role": "user", "content": chunk }
                    ]
                });
                if keyless {
                    body["chat_template_kwargs"] = json!({ "enable_thinking": false });
                }
                (
                    ProviderHttpRequest {
                        method: "POST".to_string(),
                        url: full_url,
                        headers,
                        body: body.to_string(),
                        timeout_ms,
                    },
                    LlmEndpointKind::OpenAiCompatible,
                )
            }
        };

        if is_airgap_blocked_for_url(&self.config, self.compliance.as_deref(), &req.url) {
            return Err((
                "airgap_blocked".to_string(),
                "E_AIRGAP_BLOCKED: outbound LLM translation blocked by airgap mode".to_string(),
            ));
        }
        parse_safe_endpoint_url(&req.url, true)
            .map_err(|e| ("invalid_endpoint".to_string(), e))?;

        if stream {
            let header_refs: Vec<(&str, &str)> = req
                .headers
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            let opts = self.build_http_options(req.timeout_ms, ua);
            let mut last_err = ("network".to_string(), "stream failed".to_string());
            for attempt in 0..TRANSIENT_MAX_RETRY_ATTEMPTS {
                let mut streamed = String::new();
                let mut raw_lines = Vec::new();
                let outcome = match http_post_sse_stream(
                    &req.url,
                    &header_refs,
                    req.body.as_bytes(),
                    &opts,
                    |line| {
                        raw_lines.push(line.to_string());
                        match llm_kind {
                            LlmEndpointKind::OpenAiCompatible => {
                                if let t3k_translate::SseChunkEvent::Delta(d) =
                                    parse_openai_sse_line(line)
                                {
                                    streamed.push_str(&d);
                                }
                            }
                            LlmEndpointKind::Claude => {
                                if let Some(d) = parse_claude_sse_line(line) {
                                    streamed.push_str(&d);
                                }
                            }
                            LlmEndpointKind::Gemini => {
                                if let Some(d) = parse_gemini_sse_line(line) {
                                    streamed.push_str(&d);
                                }
                            }
                            LlmEndpointKind::Ollama => {
                                if let Some((d, _)) = parse_ollama_ndjson_line(line) {
                                    streamed.push_str(&d);
                                }
                            }
                        }
                        Ok(())
                    },
                ) {
                    Ok(o) => o,
                    Err(e) => {
                        last_err = ("network".to_string(), redact_sensitive_text(&e, secrets));
                        if attempt + 1 < TRANSIENT_MAX_RETRY_ATTEMPTS {
                            std::thread::sleep(std::time::Duration::from_millis(
                                retry_backoff_ms(attempt, &req.url),
                            ));
                            continue;
                        }
                        return Err(last_err);
                    }
                };

                if !(200..300).contains(&outcome.status_code) {
                    let err_detail = outcome
                        .error_body
                        .unwrap_or_else(|| format!("http_{}", outcome.status_code));
                    last_err = (
                        map_http_status_to_error_code(outcome.status_code).to_string(),
                        redact_sensitive_text(&err_detail, secrets),
                    );
                    if is_transient_http_status(outcome.status_code)
                        && attempt + 1 < TRANSIENT_MAX_RETRY_ATTEMPTS
                    {
                        std::thread::sleep(std::time::Duration::from_millis(retry_backoff_ms(
                            attempt, &req.url,
                        )));
                        continue;
                    }
                    return Err(last_err);
                }

                let cleaned = strip_think_and_fences(&streamed);
                if !cleaned.is_empty() {
                    return Ok(cleaned);
                }
                // 若服务端忽略 `stream: true` 返回普通 JSON，则无缝回退非流式解析
                let joined = raw_lines.join("\n");
                return extract_llm_completion_text(llm_kind, &joined, false)
                    .map_err(|e| ("invalid_response".to_string(), e));
            }
            return Err(last_err);
        }

        let resp = self.send_provider_http_with_retry(&req, ua, secrets)?;
        if !(200..300).contains(&resp.status_code) {
            let body_msg = String::from_utf8_lossy(&resp.body);
            return Err((
                map_http_status_to_error_code(resp.status_code).to_string(),
                redact_sensitive_text(
                    &format!("http_{}: {}", resp.status_code, body_msg),
                    secrets,
                ),
            ));
        }
        let body_str = String::from_utf8_lossy(&resp.body);
        extract_llm_completion_text(llm_kind, &body_str, false)
            .map_err(|e| ("invalid_response".to_string(), e))
    }

    fn execute_structured_provider(
        &self,
        target: ResolvedEngineTarget<'_>,
        text: &str,
        source_lang: &str,
        target_lang: &str,
        timeout_ms: i32,
    ) -> SingleEngineTranslateResult {
        let ResolvedEngineTarget {
            display_name,
            kind,
            profile,
            ..
        } = target;
        let started = Instant::now();
        let secrets = [profile.api_key.as_str(), profile.app_id.as_str()];
        let max_chunk = match kind {
            PROVIDER_NIUTRANS => 900,
            PROVIDER_BAIDU | PROVIDER_YOUDAO | PROVIDER_ALI_TRANSLATE => 1_800,
            PROVIDER_TENCENT_TMT => 2_000,
            PROVIDER_VOLC_TRANSLATE | PROVIDER_GOOGLE_API => 4_500,
            PROVIDER_DEEPL | PROVIDER_AZURE_TRANSLATOR => 16_000,
            _ => 2_000,
        };
        let chunks = split_long_text_into_chunks(text, max_chunk);
        let mut out_parts = Vec::with_capacity(chunks.len());
        let mut detected = String::new();

        for chunk in chunks {
            match self.execute_structured_chunk_with_bisect(
                kind,
                profile,
                &chunk,
                source_lang,
                target_lang,
                timeout_ms,
                &secrets,
                0,
            ) {
                Ok((t, d)) => {
                    if detected.is_empty() && !d.is_empty() {
                        detected = d;
                    }
                    out_parts.push(t);
                }
                Err((code, detail)) => {
                    return tr_err(
                        kind,
                        display_name,
                        code,
                        redact_sensitive_text(&detail, &secrets),
                        started,
                    );
                }
            }
        }

        SingleEngineTranslateResult {
            provider_id: kind.to_string(),
            display_name: display_name.to_string(),
            success: true,
            translated_text: out_parts.join(""),
            detected_source_lang: detected,
            elapsed_ms: started.elapsed().as_millis() as u32,
            ..Default::default()
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_structured_chunk_with_bisect(
        &self,
        kind: &str,
        profile: &TranslationProfile,
        chunk: &str,
        source_lang: &str,
        target_lang: &str,
        timeout_ms: i32,
        secrets: &[&str],
        depth: usize,
    ) -> Result<(String, String), (String, String)> {
        let single_res = self.execute_single_structured_chunk(
            kind,
            profile,
            chunk,
            source_lang,
            target_lang,
            timeout_ms,
            secrets,
        );
        match single_res {
            Ok(ok) => Ok(ok),
            Err((code, detail)) => {
                if depth < MAX_BATCH_BISECT_DEPTH
                    && (is_transient_error_code(&code)
                        || code == "payload_too_large"
                        || code == "invalid_response")
                    && let Some((left, right)) = split_multiline_in_half(chunk)
                {
                    let (lt, ld) = self.execute_structured_chunk_with_bisect(
                        kind,
                        profile,
                        &left,
                        source_lang,
                        target_lang,
                        timeout_ms,
                        secrets,
                        depth + 1,
                    )?;
                    let (rt, rd) = self.execute_structured_chunk_with_bisect(
                        kind,
                        profile,
                        &right,
                        source_lang,
                        target_lang,
                        timeout_ms,
                        secrets,
                        depth + 1,
                    )?;
                    let det = if !ld.is_empty() { ld } else { rd };
                    return Ok((format!("{lt}\n{rt}"), det));
                }
                Err((code, detail))
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_single_structured_chunk(
        &self,
        kind: &str,
        profile: &TranslationProfile,
        chunk: &str,
        source_lang: &str,
        target_lang: &str,
        timeout_ms: i32,
        secrets: &[&str],
    ) -> Result<(String, String), (String, String)> {
        let chunk_vec = vec![chunk.to_string()];
        let req = match kind {
            PROVIDER_GOOGLE_API => {
                build_google_api_request(&chunk_vec, source_lang, target_lang, profile, timeout_ms)
            }
            PROVIDER_DEEPL => build_deepl_request(
                &chunk_vec,
                source_lang,
                target_lang,
                &profile.base_url,
                &profile.api_key,
                timeout_ms,
            ),
            PROVIDER_BAIDU => build_baidu_request(
                chunk,
                source_lang,
                target_lang,
                profile,
                &next_nonce_string(),
                timeout_ms,
            ),
            PROVIDER_YOUDAO => build_youdao_request(
                chunk,
                source_lang,
                target_lang,
                profile,
                &next_nonce_string(),
                unix_now_seconds(),
                timeout_ms,
            ),
            PROVIDER_TENCENT_TMT => build_tencent_tmt_request(
                &chunk_vec,
                source_lang,
                target_lang,
                profile,
                unix_now_seconds(),
                timeout_ms,
            ),
            PROVIDER_VOLC_TRANSLATE => build_volc_translate_request(
                &chunk_vec,
                source_lang,
                target_lang,
                profile,
                unix_now_seconds(),
                timeout_ms,
            ),
            PROVIDER_ALI_TRANSLATE => build_ali_translate_request(
                chunk,
                source_lang,
                target_lang,
                profile,
                &next_nonce_string(),
                unix_now_seconds(),
                timeout_ms,
            ),
            PROVIDER_AZURE_TRANSLATOR => build_azure_translator_request(
                &chunk_vec,
                source_lang,
                target_lang,
                profile,
                timeout_ms,
            ),
            PROVIDER_NIUTRANS => {
                build_niutrans_request(chunk, source_lang, target_lang, profile, timeout_ms)
            }
            _ => Err((
                "invalid_provider".to_string(),
                format!("Unsupported provider kind: {kind}"),
            )),
        }?;

        let resp = self.send_provider_http_with_retry(&req, API_CLIENT_USER_AGENT, secrets)?;
        if !(200..300).contains(&resp.status_code) {
            let body_str = String::from_utf8_lossy(&resp.body);
            return Err((
                map_http_status_to_error_code(resp.status_code).to_string(),
                format!("{kind}_http_{}: {body_str}", resp.status_code),
            ));
        }

        let body_str = String::from_utf8_lossy(&resp.body);
        match kind {
            PROVIDER_GOOGLE_API => parse_google_api_response(&body_str, 1)
                .map(|(v, d)| (v.into_iter().next().unwrap_or_default(), d)),
            PROVIDER_DEEPL => parse_deepl_translate_response(&body_str, 1)
                .map(|(v, d)| (v.into_iter().next().unwrap_or_default(), d))
                .map_err(|e| ("invalid_response".to_string(), e)),
            PROVIDER_BAIDU => {
                parse_baidu_response(&body_str).map(|(lines, d)| (lines.join("\n"), d))
            }
            PROVIDER_YOUDAO => {
                parse_youdao_response(&body_str).map(|(lines, d)| (lines.join("\n"), d))
            }
            PROVIDER_TENCENT_TMT => parse_tencent_tmt_response(&body_str, 1)
                .map(|(v, d)| (v.into_iter().next().unwrap_or_default(), d)),
            PROVIDER_VOLC_TRANSLATE => parse_volc_translate_response(&body_str, 1)
                .map(|(v, d)| (v.into_iter().next().unwrap_or_default(), d)),
            PROVIDER_ALI_TRANSLATE => parse_ali_translate_response(&body_str),
            PROVIDER_AZURE_TRANSLATOR => parse_azure_translator_response(&body_str, 1)
                .map(|(v, d)| (v.into_iter().next().unwrap_or_default(), d)),
            PROVIDER_NIUTRANS => parse_niutrans_response(&body_str),
            _ => Err(("invalid_provider".to_string(), "unsupported".to_string())),
        }
    }

    fn resolve_profile_and_kind(
        engine_id: &str,
        settings: &TranslationSettings,
    ) -> (String, TranslationProfile, String) {
        if let Some(exact) = settings.profiles.iter().find(|p| p.id == engine_id) {
            let norm = normalize_profile_kind(&exact.kind);
            let disp = if exact.display_name.trim().is_empty() {
                norm.clone()
            } else {
                exact.display_name.clone()
            };
            return (norm, exact.clone(), disp);
        }
        let norm = normalize_profile_kind(engine_id);
        if let Some(by_kind) = settings
            .profiles
            .iter()
            .filter(|p| p.enabled && normalize_profile_kind(&p.kind) == norm)
            .min_by_key(|p| p.priority)
        {
            let disp = if by_kind.display_name.trim().is_empty() {
                norm.clone()
            } else {
                by_kind.display_name.clone()
            };
            return (norm, by_kind.clone(), disp);
        }

        let synthetic = match norm.as_str() {
            PROVIDER_OPENAI_COMPATIBLE => {
                let mut p = TranslationProfile::default();
                p.id = engine_id.to_string();
                p.kind = norm.clone();
                p.display_name = if settings.openai_model.trim().is_empty() {
                    "OpenAI".to_string()
                } else {
                    settings.openai_model.clone()
                };
                p.base_url = settings.openai_base_url.clone();
                p.model = settings.openai_model.clone();
                p.api_key = settings.openai_api_key.clone();
                p
            }
            PROVIDER_DEEPL => {
                let mut p = TranslationProfile::default();
                p.id = engine_id.to_string();
                p.kind = norm.clone();
                p.display_name = "DeepL".to_string();
                p.base_url = settings.deepl_base_url.clone();
                p.api_key = settings.deepl_api_key.clone();
                p
            }
            PROVIDER_CLAUDE => {
                let mut p = TranslationProfile::default();
                p.id = engine_id.to_string();
                p.kind = norm.clone();
                p.display_name = if settings.claude_model.trim().is_empty() {
                    "Claude".to_string()
                } else {
                    settings.claude_model.clone()
                };
                p.base_url = settings.claude_base_url.clone();
                p.model = settings.claude_model.clone();
                p.api_key = settings.claude_api_key.clone();
                p
            }
            PROVIDER_INDEX_TRANSLATE => {
                let mut p = TranslationProfile::default();
                p.id = engine_id.to_string();
                p.kind = norm.clone();
                p.display_name = "Index-Translate".to_string();
                p.base_url = INDEX_TRANSLATE_BASE_URL.to_string();
                p.model = INDEX_TRANSLATE_DEFAULT_MODEL.to_string();
                p
            }
            _ => {
                let mut p = TranslationProfile::default();
                p.id = engine_id.to_string();
                p.kind = norm.clone();
                p.display_name = norm.clone();
                p
            }
        };
        let disp = synthetic.display_name.clone();
        (norm, synthetic, disp)
    }
}

fn fnv1a_64_pair(a: &str, b: &str) -> String {
    const FNV_OFFSET_1: u64 = 14_695_981_039_346_656_037;
    const FNV_OFFSET_2: u64 = 0x517c_c1b7_2722_0a95;
    const FNV_PRIME: u64 = 1_099_511_628_211;
    let mut h1 = FNV_OFFSET_1;
    let mut h2 = FNV_OFFSET_2;
    for byte in a.as_bytes().iter().chain(b"\x1F").chain(b.as_bytes()) {
        h1 ^= u64::from(*byte);
        h1 = h1.wrapping_mul(FNV_PRIME);
        h2 = h2.wrapping_mul(FNV_PRIME) ^ u64::from(*byte);
    }
    format!("{h1:016x}{h2:016x}")
}

impl WinHttpSingleEngineExecutor {
    /// 支持显式 `bypass_cache` 的单引擎翻译入口（连接测试与用户重译强制穿透短期缓存）。
    pub fn translate_single_with_options(
        &self,
        engine_id: &str,
        text: &str,
        source_lang: &str,
        target_lang: &str,
        settings: &TranslationSettings,
        bypass_cache: bool,
    ) -> SingleEngineTranslateResult {
        if text.trim().is_empty() {
            return SingleEngineTranslateResult {
                provider_id: engine_id.to_string(),
                display_name: engine_id.to_string(),
                success: false,
                error_code: "empty_input".to_string(),
                error_detail: "input text is empty".to_string(),
                ..Default::default()
            };
        }

        let (kind, profile, display_name) = Self::resolve_profile_and_kind(engine_id, settings);
        let timeout_ms = settings.timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS);

        // 短期线程安全 LRU 译文缓存（按引擎+凭据指纹+源语+目标语+提示词预设+正文，严禁绕过 Airgap 阻断，跳过 mock 覆盖与超大正文）
        let airgap_active = match self.compliance.as_deref() {
            Some(c) => c.is_airgap_mode_enabled(&self.config),
            None => self.config.is_airgap_mode_enabled(),
        };
        let cache_eligible = !bypass_cache
            && !airgap_active
            && text.len() <= 4096
            && self
                .edge_origins_override
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .is_none()
            && self
                .google_free_url_override
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .is_none();
        let cred_fp = fnv1a_64_pair(profile.api_key.trim(), profile.app_id.trim());
        let cache_key = if cache_eligible && kind != PROVIDER_AUTO_FREE {
            Some(format!(
                "{engine_id}|{kind}|{cred_fp}|{}|{}|{}|{}|{}|{}|{}|{text}",
                profile.base_url.trim(),
                profile.model.trim(),
                canonicalize_language_code(source_lang),
                canonicalize_language_code(target_lang),
                settings.prompt_preset,
                settings.custom_system_prompt,
                settings.glossary_text
            ))
        } else {
            None
        };
        if let Some(ref key) = cache_key
            && let Some(mut hit) = self.lookup_cached_translation(key)
        {
            hit.provider_id = engine_id.to_string();
            hit.elapsed_ms = 0;
            return hit;
        }

        let mut res = match kind.as_str() {
            PROVIDER_AUTO_FREE => {
                let order = if settings.free_primary == "google" {
                    [
                        PROVIDER_GOOGLE_FREE,
                        PROVIDER_EDGE_FREE,
                        PROVIDER_INDEX_TRANSLATE,
                    ]
                } else {
                    [
                        PROVIDER_EDGE_FREE,
                        PROVIDER_GOOGLE_FREE,
                        PROVIDER_INDEX_TRANSLATE,
                    ]
                };
                let mut final_res = SingleEngineTranslateResult::default();
                for cand in order {
                    final_res = self.translate_single_with_options(
                        cand,
                        text,
                        source_lang,
                        target_lang,
                        settings,
                        bypass_cache,
                    );
                    if final_res.success || final_res.error_code == "airgap_blocked" {
                        break;
                    }
                }
                final_res
            }
            PROVIDER_EDGE_FREE => {
                self.execute_edge_free(&display_name, text, source_lang, target_lang, timeout_ms)
            }
            PROVIDER_GOOGLE_FREE => {
                self.execute_google_free(&display_name, text, source_lang, target_lang, timeout_ms)
            }
            PROVIDER_INDEX_TRANSLATE
            | PROVIDER_OPENAI_COMPATIBLE
            | PROVIDER_CLAUDE
            | PROVIDER_GEMINI
            | PROVIDER_OLLAMA => self.execute_llm_translation(
                ResolvedEngineTarget {
                    engine_id,
                    display_name: &display_name,
                    kind: &kind,
                    profile: &profile,
                },
                text,
                source_lang,
                target_lang,
                settings,
            ),
            PROVIDER_GOOGLE_API
            | PROVIDER_DEEPL
            | PROVIDER_BAIDU
            | PROVIDER_YOUDAO
            | PROVIDER_TENCENT_TMT
            | PROVIDER_VOLC_TRANSLATE
            | PROVIDER_ALI_TRANSLATE
            | PROVIDER_AZURE_TRANSLATOR
            | PROVIDER_NIUTRANS => self.execute_structured_provider(
                ResolvedEngineTarget {
                    engine_id,
                    display_name: &display_name,
                    kind: &kind,
                    profile: &profile,
                },
                text,
                source_lang,
                target_lang,
                timeout_ms,
            ),
            _ => SingleEngineTranslateResult {
                provider_id: engine_id.to_string(),
                display_name,
                success: false,
                error_code: "unsupported_provider".to_string(),
                error_detail: format!("Unsupported translation provider: {kind}"),
                ..Default::default()
            },
        };

        res.provider_id = engine_id.to_string();
        if let Some(key) = cache_key
            && res.success
        {
            self.store_cached_translation(key, &res);
        }
        res
    }
}

impl SingleEngineExecutor for WinHttpSingleEngineExecutor {
    fn translate_single(
        &self,
        engine_id: &str,
        text: &str,
        source_lang: &str,
        target_lang: &str,
        settings: &TranslationSettings,
    ) -> SingleEngineTranslateResult {
        self.translate_single_with_options(
            engine_id,
            text,
            source_lang,
            target_lang,
            settings,
            false,
        )
    }
}

