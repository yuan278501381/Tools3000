//! 翻译网关适配器 (`translate_gateway.rs`)：
//! 真实动态 `winhttp.dll` 多源翻译执行器、通用 LLM 补全执行器、词典查词与 VLM 视觉 OCR 传输层。
//!
//! 严格遵循：
//! - 冷启动零静态导入（按需经 `crate::http_client` 动态加载 `winhttp.dll`）；
//! - `network.airgapMode` 硬拦截（公网请求 100% 阻断，可选本机环回放行）；
//! - 全路径异常与日志脱敏（严禁在日志或返回值中泄露 `api_key`/`secret`/`token`）。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_config::ConfigStore;
use t3k_logging::t3k_warn;
use t3k_translate::constants::*;
use t3k_translate::*;

use crate::compliance_guard::ComplianceGuard;
use crate::http_client::{
    HttpFullResponse, HttpRequestOptions, http_post_sse_stream, http_request_with_options,
};

const BROWSER_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0";
const INDEX_TRANSLATE_USER_AGENT: &str = "Index-Translate-Client/1.0";
const API_CLIENT_USER_AGENT: &str = "Tools3000/1.7 (Windows)";

static NONCE_SEQ: AtomicU64 = AtomicU64::new(1);

fn unix_now_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn next_nonce_string() -> String {
    let seq = NONCE_SEQ.fetch_add(1, Ordering::Relaxed);
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    format!("{ts}_{seq}")
}

fn tr_err(
    provider_id: &str,
    display_name: &str,
    code: impl Into<String>,
    detail: impl Into<String>,
    started: Instant,
) -> SingleEngineTranslateResult {
    SingleEngineTranslateResult {
        provider_id: provider_id.to_string(),
        display_name: display_name.to_string(),
        success: false,
        error_code: code.into(),
        error_detail: detail.into(),
        elapsed_ms: started.elapsed().as_millis() as u32,
        ..Default::default()
    }
}

fn llm_err(
    spec: &LlmEndpointSpec,
    code: &str,
    msg: impl Into<String>,
    started: Instant,
) -> LlmCompletionResult {
    LlmCompletionResult {
        model_used: spec.model.clone(),
        provider_name: spec.display_name.clone(),
        error_code: code.to_string(),
        error_message: msg.into(),
        elapsed_ms: started.elapsed().as_millis() as u32,
        ..Default::default()
    }
}

fn vlm_err(
    model: &str,
    code: &str,
    detail: impl Into<String>,
    fallback: bool,
    started: Instant,
) -> VlmRecognizeOutcome {
    let msg = detail.into();
    VlmRecognizeOutcome {
        model_used: model.to_string(),
        error_code: code.to_string(),
        error_detail: msg.clone(),
        error: if msg.is_empty() { Some(code.to_string()) } else { Some(msg) },
        fallback_recommended: fallback,
        elapsed_ms: started.elapsed().as_millis() as u32,
        ..Default::default()
    }
}

fn is_airgap_blocked_for_url(
    config: &ConfigStore,
    compliance: Option<&ComplianceGuard>,
    url: &str,
) -> bool {
    let airgap = match compliance {
        Some(c) => c.is_airgap_mode_enabled(config),
        None => config.is_airgap_mode_enabled(),
    };
    if !airgap {
        return false;
    }
    let allow_loopback = config.get_or("/network/allowLoopbackInAirgap", false)
        || config.get_or("/translate/allowLocalInAirgap", false);
    !(allow_loopback && is_loopback_http_url(url))
}

struct ResolvedEngineTarget<'a> {
    engine_id: &'a str,
    display_name: &'a str,
    kind: &'a str,
    profile: &'a TranslationProfile,
}

fn configured_proxy_url(config: &ConfigStore) -> Option<String> {
    let p1 = config.get_or("/network/proxyUrl", String::new());
    if !p1.trim().is_empty() {
        return Some(p1.trim().to_string());
    }
    let p2 = config.get_or("/translate/proxyUrl", String::new());
    if !p2.trim().is_empty() {
        return Some(p2.trim().to_string());
    }
    None
}

fn map_http_status_to_error_code(status_code: u16) -> &'static str {
    match status_code {
        401 | 403 => "auth_failed",
        429 | 456 => "rate_limited",
        _ => "http_error",
    }
}

fn encode_base64_standard(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b1 & 0x0F) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(b2 & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[derive(Debug, Clone)]
struct EdgeSessionCache {
    origin: String,
    creds: BingTranslatorCreds,
    cookie_header: String,
    expires_at_unix: i64,
    req_seq: u32,
}

/// 真实 WinHTTP 多源单引擎翻译执行器（支持全部 16+ 翻译引擎、Edge 8 分钟缓存与多 `Set-Cookie` 复用）。
pub struct WinHttpSingleEngineExecutor {
    config: Arc<ConfigStore>,
    compliance: Option<Arc<ComplianceGuard>>,
    edge_cache: Mutex<Option<EdgeSessionCache>>,
    edge_origins_override: Mutex<Option<Vec<String>>>,
    google_free_url_override: Mutex<Option<String>>,
    use_streaming: bool,
}

impl WinHttpSingleEngineExecutor {
    pub fn new(config: Arc<ConfigStore>, compliance: Option<Arc<ComplianceGuard>>) -> Self {
        Self {
            config,
            compliance,
            edge_cache: Mutex::new(None),
            edge_origins_override: Mutex::new(None),
            google_free_url_override: Mutex::new(None),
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

                if resp.status_code == 401 || resp.status_code == 403 {
                    self.clear_edge_cache();
                    last_err = (
                        "auth_failed".to_string(),
                        format!("bing_http_{}", resp.status_code),
                    );
                    if attempt == 0 {
                        continue;
                    }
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
            let chunk_res = self.execute_single_llm_chunk(
                kind,
                profile,
                &system_prompt,
                &chunk,
                settings.timeout_ms,
                &secrets,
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

        if stream {
            let header_refs: Vec<(&str, &str)> = req
                .headers
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            let opts = self.build_http_options(req.timeout_ms, ua);
            let mut streamed = String::new();
            let mut raw_lines = Vec::new();
            let outcome = http_post_sse_stream(&req.url, &header_refs, req.body.as_bytes(), &opts, |line| {
                raw_lines.push(line.to_string());
                match llm_kind {
                    LlmEndpointKind::OpenAiCompatible => {
                        if let t3k_translate::SseChunkEvent::Delta(d) = parse_openai_sse_line(line) {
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
            })
            .map_err(|e| ("network".to_string(), redact_sensitive_text(&e, secrets)))?;

            if !(200..300).contains(&outcome.status_code) {
                let err_detail = outcome
                    .error_body
                    .unwrap_or_else(|| format!("http_{}", outcome.status_code));
                return Err((
                    map_http_status_to_error_code(outcome.status_code).to_string(),
                    redact_sensitive_text(&err_detail, secrets),
                ));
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

        let resp = self.send_provider_http(&req, ua, secrets)?;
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
            let chunk_vec = vec![chunk.clone()];
            let req_res = match kind {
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
                    &chunk,
                    source_lang,
                    target_lang,
                    profile,
                    &next_nonce_string(),
                    timeout_ms,
                ),
                PROVIDER_YOUDAO => build_youdao_request(
                    &chunk,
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
                    &chunk,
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
                    build_niutrans_request(&chunk, source_lang, target_lang, profile, timeout_ms)
                }
                _ => Err((
                    "invalid_provider".to_string(),
                    format!("Unsupported provider kind: {kind}"),
                )),
            };

            let req = match req_res {
                Ok(r) => r,
                Err((code, detail)) => {
                    return tr_err(kind, display_name, code, redact_sensitive_text(&detail, &secrets), started);
                }
            };

            let resp = match self.send_provider_http(&req, API_CLIENT_USER_AGENT, &secrets) {
                Ok(r) => r,
                Err((code, detail)) => {
                    return tr_err(kind, display_name, code, redact_sensitive_text(&detail, &secrets), started);
                }
            };

            if !(200..300).contains(&resp.status_code) {
                let body_str = String::from_utf8_lossy(&resp.body);
                return tr_err(
                    kind,
                    display_name,
                    map_http_status_to_error_code(resp.status_code),
                    redact_sensitive_text(&format!("{kind}_http_{}: {body_str}", resp.status_code), &secrets),
                    started,
                );
            }

            let body_str = String::from_utf8_lossy(&resp.body);
            let parsed = match kind {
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
            };

            match parsed {
                Ok((t, d)) => {
                    if detected.is_empty() && !d.is_empty() {
                        detected = d;
                    }
                    out_parts.push(t);
                }
                Err((code, detail)) => {
                    return tr_err(kind, display_name, code, redact_sensitive_text(&detail, &secrets), started);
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
            PROVIDER_OPENAI_COMPATIBLE => TranslationProfile {
                id: engine_id.to_string(),
                kind: norm.clone(),
                display_name: if settings.openai_model.trim().is_empty() {
                    "OpenAI".to_string()
                } else {
                    settings.openai_model.clone()
                },
                base_url: settings.openai_base_url.clone(),
                model: settings.openai_model.clone(),
                api_key: settings.openai_api_key.clone(),
                ..Default::default()
            },
            PROVIDER_DEEPL => TranslationProfile {
                id: engine_id.to_string(),
                kind: norm.clone(),
                display_name: "DeepL".to_string(),
                base_url: settings.deepl_base_url.clone(),
                api_key: settings.deepl_api_key.clone(),
                ..Default::default()
            },
            PROVIDER_CLAUDE => TranslationProfile {
                id: engine_id.to_string(),
                kind: norm.clone(),
                display_name: if settings.claude_model.trim().is_empty() {
                    "Claude".to_string()
                } else {
                    settings.claude_model.clone()
                },
                base_url: settings.claude_base_url.clone(),
                model: settings.claude_model.clone(),
                api_key: settings.claude_api_key.clone(),
                ..Default::default()
            },
            PROVIDER_INDEX_TRANSLATE => TranslationProfile {
                id: engine_id.to_string(),
                kind: norm.clone(),
                display_name: "Index-Translate".to_string(),
                base_url: INDEX_TRANSLATE_BASE_URL.to_string(),
                model: INDEX_TRANSLATE_DEFAULT_MODEL.to_string(),
                ..Default::default()
            },
            _ => TranslationProfile {
                id: engine_id.to_string(),
                kind: norm.clone(),
                display_name: norm.clone(),
                ..Default::default()
            },
        };
        let disp = synthetic.display_name.clone();
        (norm, synthetic, disp)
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
                    final_res =
                        self.translate_single(cand, text, source_lang, target_lang, settings);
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
        res
    }
}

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

// ── VLM Vision OCR 公开配置解析与 WinHTTP 执行器（供 M6 `ocr_rpc.rs` 接线）─────

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomVlmResolvedConfig {
    pub enabled: bool,
    pub base_url: String,
    #[serde(skip_serializing)]
    pub api_key: String,
    pub model: String,
    pub is_claude: bool,
    pub fallback_local: bool,
    pub reuse_translate_creds: bool,
    pub timeout_ms: i32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VlmRecognizeOutcome {
    pub success: bool,
    pub text: String,
    pub lines: Vec<VlmRegionLine>,
    pub has_bboxes: bool,
    pub model_used: String,
    pub provider_name: String,
    pub elapsed_ms: u32,
    pub error_code: String,
    pub error_detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub fallback_recommended: bool,
}

/// 从 `payload` 与 `ConfigStore`（`/ocr/customVlm*` 及 `/translate/vlmOcr*`）合并解析生效 VLM 配置。
pub fn resolve_vlm_config(config: &ConfigStore, payload: &Value) -> CustomVlmResolvedConfig {
    let mut cfg = CustomVlmResolvedConfig {
        enabled: config.get_or("/ocr/customVlmEnabled", false)
            || config.get_or("/translate/vlmOcrEnabled", false),
        base_url: config.get_or("/ocr/customVlmBaseUrl", String::new()),
        api_key: {
            let enc = config.get_or("/ocr/customVlmApiKeyEnc", String::new());
            if !enc.is_empty() {
                unprotect_secret_from_storage(&enc)
            } else {
                unprotect_secret_from_storage(&config.get_or("/ocr/customVlmApiKey", String::new()))
            }
        },
        model: {
            let m = config.get_or("/ocr/customVlmModel", String::new());
            if m.trim().is_empty() { config.get_or("/translate/vlmOcrModel", String::new()) } else { m }
        },
        is_claude: config.get_or("/ocr/customVlmIsClaude", false),
        fallback_local: config.get_or("/ocr/customVlmFallbackLocal", true),
        reuse_translate_creds: config.get_or("/ocr/customVlmReuseTranslateCreds", false),
        timeout_ms: config.get_or("/ocr/customVlmTimeoutMs", 30_000),
    };

    if let Some(v) = payload.get("baseUrl").or_else(|| payload.get("customVlmBaseUrl")).and_then(Value::as_str)
        && !v.trim().is_empty()
    {
        cfg.base_url = v.trim().to_string();
    }
    let clear_key = payload.get("clearApiKey").and_then(Value::as_bool).unwrap_or(false)
        || payload.get("clearCustomVlmApiKey").and_then(Value::as_bool).unwrap_or(false);
    if clear_key {
        cfg.api_key.clear();
    } else if let Some(v) = payload.get("apiKey").or_else(|| payload.get("customVlmApiKey")).and_then(Value::as_str)
        && !v.trim().is_empty()
    {
        cfg.api_key = v.trim().to_string();
    }
    if let Some(v) = payload.get("model").or_else(|| payload.get("customVlmModel")).and_then(Value::as_str)
        && !v.trim().is_empty()
    {
        cfg.model = v.trim().to_string();
    }
    if let Some(b) = payload.get("isClaude").and_then(Value::as_bool) {
        cfg.is_claude = b;
    }
    if let Some(b) = payload.get("fallbackLocal").and_then(Value::as_bool) {
        cfg.fallback_local = b;
    }
    if let Some(b) = payload.get("reuseTranslateCreds").or_else(|| payload.get("customVlmReuseTranslateCreds")).and_then(Value::as_bool) {
        cfg.reuse_translate_creds = b;
    }
    if let Some(ms) = payload.get("timeoutMs").and_then(Value::as_i64) {
        cfg.timeout_ms = ms as i32;
    }

    if cfg.reuse_translate_creds || cfg.base_url.trim().is_empty() {
        let tr_settings = load_settings_from_store(config);
        let best = select_best_llm_profile(&tr_settings);
        if best.available {
            if cfg.base_url.trim().is_empty() {
                cfg.base_url = best.full_url;
                cfg.is_claude = best.is_claude;
            }
            if cfg.api_key.trim().is_empty() {
                cfg.api_key = best.api_key;
            }
            if cfg.model.trim().is_empty() {
                cfg.model = if !tr_settings.vlm_ocr_model.trim().is_empty() {
                    tr_settings.vlm_ocr_model
                } else {
                    best.model
                };
            }
        }
    }

    if cfg.base_url.to_ascii_lowercase().contains("anthropic.com") {
        cfg.is_claude = true;
    }
    cfg.timeout_ms = cfg.timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS);
    cfg
}

/// 执行真实 WinHTTP VLM Vision OCR 识图（OpenAI/Claude Vision + `0..1000` 结构化区域坐标还原）。
pub fn execute_vlm_recognize(
    config: &ConfigStore,
    compliance: Option<&ComplianceGuard>,
    payload: &Value,
) -> VlmRecognizeOutcome {
    let started = Instant::now();
    let cfg = resolve_vlm_config(config, payload);
    let image_width = payload
        .get("imageWidth")
        .and_then(Value::as_i64)
        .unwrap_or(1000) as i32;
    let image_height = payload
        .get("imageHeight")
        .and_then(Value::as_i64)
        .unwrap_or(1000) as i32;
    let structured_regions = payload
        .get("structuredRegions")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let mode = match payload
        .get("mode")
        .and_then(Value::as_str)
        .unwrap_or("general")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "formula" => VlmOcrMode::Formula,
        "table" => VlmOcrMode::Table,
        "handwriting" => VlmOcrMode::Handwriting,
        _ => VlmOcrMode::General,
    };

    // 若调用方已直接传入 rawResponse，走纯解析兼容路径
    if let Some(raw_resp) = payload
        .get("rawResponse")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        let parsed = parse_structured_regions_response(raw_resp, image_width, image_height);
        let err_opt = if parsed.success { None } else { Some(parsed.error_detail.clone()) };
        return VlmRecognizeOutcome {
            success: parsed.success,
            text: parsed.raw_text,
            lines: parsed.lines,
            has_bboxes: parsed.has_bboxes,
            model_used: cfg.model,
            provider_name: "vlm_raw_parse".to_string(),
            elapsed_ms: started.elapsed().as_millis() as u32,
            error_code: parsed.error_code,
            error_detail: parsed.error_detail,
            error: err_opt,
            fallback_recommended: !parsed.success && cfg.fallback_local,
        };
    }

    let base64_png = if let Some(b64) = payload
        .get("imageBase64")
        .or_else(|| payload.get("base64Png"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        b64.to_string()
    } else if let Some(img_path) = payload
        .get("imagePath")
        .or_else(|| payload.get("path"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        match std::fs::read(img_path) {
            Ok(bytes) => encode_base64_standard(&bytes),
            Err(err) => return vlm_err("", "image_read_failed", format!("failed to read image: {err}"), cfg.fallback_local, started),
        }
    } else {
        return vlm_err("", "empty_input", "imageBase64 or imagePath is required", cfg.fallback_local, started);
    };

    let explicit_test_url = payload
        .get("testUrl")
        .or_else(|| payload.get("test_url"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if cfg.base_url.trim().is_empty() && explicit_test_url.is_none() {
        return vlm_err("", "missing_base_url", "Custom VLM baseUrl is not configured", cfg.fallback_local, started);
    }
    if is_keyless_public_openai_url(&cfg.base_url) {
        return vlm_err("", "vlm_model_required", "Index-Translate is text-only and does not support vision OCR", cfg.fallback_local, started);
    }

    let full_url = if let Some(u) = explicit_test_url {
        u
    } else if cfg.is_claude {
        match normalize_claude_messages_url(&cfg.base_url) {
            Some(u) => u,
            None => return vlm_err("", "invalid_base_url", "Invalid Claude VLM endpoint URL", cfg.fallback_local, started),
        }
    } else {
        match normalize_openai_chat_url(&cfg.base_url) {
            Some(u) => u,
            None => return vlm_err("", "invalid_base_url", "Invalid OpenAI VLM endpoint URL", cfg.fallback_local, started),
        }
    };

    if is_airgap_blocked_for_url(config, compliance, &full_url) {
        if let Some(c) = compliance {
            c.record_audit("ocr.recognizeVlm", &full_url, "E_AIRGAP_BLOCKED", "L0");
        }
        return vlm_err("", "airgap_blocked", "E_AIRGAP_BLOCKED: airgap mode blocks outbound VLM OCR", cfg.fallback_local, started);
    }

    let secrets = [cfg.api_key.as_str()];
    if cfg.api_key.trim().is_empty() && !is_loopback_http_url(&full_url) {
        return vlm_err("", "missing_api_key", "API key is required for non-local VLM endpoint", cfg.fallback_local, started);
    }

    let model = if cfg.model.trim().is_empty() {
        DEFAULT_OPENAI_MODEL.to_string()
    } else {
        cfg.model.clone()
    };
    let prompt = if structured_regions {
        build_structured_region_prompt()
    } else {
        build_vlm_prompt_for_mode(mode)
    };
    let body_json = if cfg.is_claude {
        build_claude_vision_payload(&model, prompt, &base64_png)
    } else {
        build_openai_vision_payload(&model, prompt, &base64_png)
    };

    let mut headers = vec![("Content-Type".to_string(), "application/json; charset=utf-8".to_string())];
    if cfg.is_claude {
        headers.push(("anthropic-version".to_string(), "2023-06-01".to_string()));
        if !cfg.api_key.trim().is_empty() {
            headers.push(("x-api-key".to_string(), cfg.api_key.trim().to_string()));
        }
    } else if !cfg.api_key.trim().is_empty() {
        headers.push((
            "Authorization".to_string(),
            format!("Bearer {}", cfg.api_key.trim()),
        ));
    }
    let header_refs: Vec<(&str, &str)> = headers
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let body_bytes = body_json.to_string().into_bytes();
    let opts = HttpRequestOptions {
        timeout_ms: cfg.timeout_ms,
        user_agent: Some(API_CLIENT_USER_AGENT.to_string()),
        proxy_url: configured_proxy_url(config),
        ..Default::default()
    };

    let resp = match http_request_with_options("POST", &full_url, &header_refs, Some(&body_bytes), &opts) {
        Ok(r) => r,
        Err(err) => return vlm_err(&model, "network", redact_sensitive_text(&err, &secrets), cfg.fallback_local, started),
    };

    let body_str = String::from_utf8_lossy(&resp.body);
    if !(200..300).contains(&resp.status_code) {
        return vlm_err(
            &model,
            map_http_status_to_error_code(resp.status_code),
            redact_sensitive_text(&format!("vlm_http_{}: {body_str}", resp.status_code), &secrets),
            cfg.fallback_local,
            started,
        );
    }

    let raw_content = match parse_vlm_text_response(cfg.is_claude, &body_str) {
        Ok(txt) => txt,
        Err(err) => return vlm_err(&model, "invalid_response", redact_sensitive_text(&err, &secrets), cfg.fallback_local, started),
    };

    if structured_regions {
        let parsed = parse_structured_regions_response(&raw_content, image_width, image_height);
        let err_opt = if parsed.success { None } else { Some(parsed.error_detail.clone()) };
        return VlmRecognizeOutcome {
            success: parsed.success,
            text: parsed.raw_text,
            lines: parsed.lines,
            has_bboxes: parsed.has_bboxes,
            model_used: model.clone(),
            provider_name: if cfg.is_claude { format!("Claude ({model})") } else { model },
            elapsed_ms: started.elapsed().as_millis() as u32,
            error_code: parsed.error_code,
            error_detail: parsed.error_detail,
            error: err_opt,
            fallback_recommended: !parsed.success && cfg.fallback_local,
        };
    }

    let ok = !raw_content.trim().is_empty();
    VlmRecognizeOutcome {
        success: ok,
        text: raw_content,
        model_used: model.clone(),
        provider_name: if cfg.is_claude { format!("Claude ({model})") } else { model },
        elapsed_ms: started.elapsed().as_millis() as u32,
        error_code: if ok { String::new() } else { "empty_response".to_string() },
        error_detail: if ok { String::new() } else { "Vision model returned empty content".to_string() },
        error: if ok { None } else { Some("Vision model returned empty content".to_string()) },
        fallback_recommended: !ok && cfg.fallback_local,
        ..Default::default()
    }
}

/// 生成纯 Rust 合成测试 PNG（8x8 RGB 白色无压缩 zlib 块），供 `ocr.testCustomVlm` 端到端发送多模态识图请求。
fn build_synthetic_test_png_base64() -> String {
    fn crc32(data: &[u8]) -> u32 {
        let mut c = 0xFFFF_FFFFu32;
        for &b in data {
            c ^= u32::from(b);
            for _ in 0..8 {
                c = if (c & 1) != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
            }
        }
        !c
    }
    fn push_chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        out.extend_from_slice(tag);
        out.extend_from_slice(payload);
        let mut crc_in = Vec::with_capacity(4 + payload.len());
        crc_in.extend_from_slice(tag);
        crc_in.extend_from_slice(payload);
        out.extend_from_slice(&crc32(&crc_in).to_be_bytes());
    }
    let (w, h) = (8u32, 8u32);
    let mut raw_scan = Vec::with_capacity((h as usize) * (1 + (w as usize) * 3));
    for _ in 0..h {
        raw_scan.push(0); // filter none
        raw_scan.extend(std::iter::repeat_n(255u8, (w as usize) * 3));
    }
    let (mut s1, mut s2) = (1u32, 0u32);
    for &b in &raw_scan {
        s1 = (s1 + u32::from(b)) % 65521;
        s2 = (s2 + s1) % 65521;
    }
    let mut zlib = Vec::with_capacity(7 + raw_scan.len() + 4);
    zlib.extend_from_slice(&[0x78, 0x01, 0x01]);
    let len16 = raw_scan.len() as u16;
    zlib.extend_from_slice(&len16.to_le_bytes());
    zlib.extend_from_slice(&(!len16).to_le_bytes());
    zlib.extend_from_slice(&raw_scan);
    zlib.extend_from_slice(&((s2 << 16) | s1).to_be_bytes());

    let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8-bit RGB
    push_chunk(&mut png, b"IHDR", &ihdr);
    push_chunk(&mut png, b"IDAT", &zlib);
    push_chunk(&mut png, b"IEND", &[]);
    encode_base64_standard(&png)
}

/// 实测自定义 VLM 多模态识图端点（发送合成测试图像 Vision 请求，1:1 对齐 GPUI `ocr_recognize.rs` 契约）。
pub fn execute_vlm_test(
    config: &ConfigStore,
    compliance: Option<&ComplianceGuard>,
    payload: &Value,
) -> Value {
    let cfg = resolve_vlm_config(config, payload);
    let base_url = cfg.base_url.trim().trim_end_matches('/').to_string();
    let model = cfg.model.trim().to_string();
    let has_test_url = payload
        .get("testUrl")
        .or_else(|| payload.get("test_url"))
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty());

    let mut synth = payload.clone();
    if let Some(obj) = synth.as_object_mut() {
        obj.entry("imageBase64".to_string()).or_insert_with(|| json!(build_synthetic_test_png_base64()));
        obj.entry("imageWidth".to_string()).or_insert_with(|| json!(8));
        obj.entry("imageHeight".to_string()).or_insert_with(|| json!(8));
        obj.entry("structuredRegions".to_string()).or_insert_with(|| json!(true));
        obj.entry("timeoutMs".to_string()).or_insert_with(|| json!(15_000));
    }
    if model.is_empty() && !has_test_url {
        return json!({
            "success": false, "ok": false, "latencyMs": 0, "elapsedMs": 0,
            "lineCount": 0, "hasBboxes": false, "recognizedText": "",
            "model": model, "baseUrl": base_url,
            "errorCode": "missing_model", "error": "empty model",
        });
    }
    let out = execute_vlm_recognize(config, compliance, &synth);
    let lat = out.elapsed_ms as u64;
    let err_code = if out.success || out.error_code.is_empty() { None } else { Some(out.error_code.clone()) };
    let err_msg = if out.success {
        None
    } else {
        out.error.clone().or_else(|| if out.error_detail.is_empty() { err_code.clone() } else { Some(out.error_detail.clone()) })
    };
    json!({
        "success": out.success,
        "ok": out.success,
        "latencyMs": lat,
        "elapsedMs": lat,
        "lineCount": out.lines.len(),
        "hasBboxes": out.has_bboxes,
        "recognizedText": out.text,
        "model": if out.model_used.is_empty() { model } else { out.model_used },
        "baseUrl": base_url,
        "errorCode": err_code,
        "error": err_msg,
    })
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    use t3k_translate::{SingleEngineExecutor, TranslationProfile, TranslationSettings};

    use super::*;

    fn read_http_request(stream: &mut std::net::TcpStream) -> String {
        let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
        let mut buf = Vec::new();
        let mut tmp = [0u8; 2048];
        let mut expected_total = None;
        loop {
            match stream.read(&mut tmp) {
                Ok(0) => break,
                Ok(n) => {
                    buf.extend_from_slice(&tmp[..n]);
                    if expected_total.is_none()
                        && let Some(hdr_end) =
                            String::from_utf8_lossy(&buf).find("\r\n\r\n")
                    {
                        let hdr_str = String::from_utf8_lossy(&buf[..hdr_end]);
                        let cl = hdr_str
                            .lines()
                            .find_map(|l| {
                                let (k, v) = l.split_once(':')?;
                                if k.trim().eq_ignore_ascii_case("Content-Length") {
                                    v.trim().parse::<usize>().ok()
                                } else {
                                    None
                                }
                            })
                            .unwrap_or(0);
                        expected_total = Some(hdr_end + 4 + cl);
                    }
                    if let Some(total) = expected_total
                        && buf.len() >= total
                    {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        String::from_utf8_lossy(&buf).into_owned()
    }

    fn write_http_response(stream: &mut std::net::TcpStream, status: &str, extra: &[&str], body: &str) {
        let mut raw = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\n", body.len());
        for h in extra {
            raw.push_str(h);
            raw.push_str("\r\n");
        }
        raw.push_str("Connection: close\r\n\r\n");
        raw.push_str(body);
        stream.write_all(raw.as_bytes()).unwrap();
        let _ = stream.flush();
        let _ = stream.shutdown(std::net::Shutdown::Write);
    }

    struct MockServerGuard {
        stop: Arc<std::sync::atomic::AtomicBool>,
        handle: Option<thread::JoinHandle<()>>,
    }

    impl Drop for MockServerGuard {
        fn drop(&mut self) {
            self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }

    fn spawn_mock_server<F>(max_requests: usize, mut handler: F) -> (std::net::SocketAddr, MockServerGuard)
    where
        F: FnMut(usize, &str, &mut std::net::TcpStream) + Send + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let handle = thread::spawn(move || {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
            let mut idx = 0usize;
            while idx < max_requests
                && !stop_bg.load(std::sync::atomic::Ordering::Relaxed)
                && std::time::Instant::now() < deadline
            {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let req = read_http_request(&mut stream);
                        handler(idx, &req, &mut stream);
                        idx += 1;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(std::time::Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        (addr, MockServerGuard { stop, handle: Some(handle) })
    }

    #[test]
    fn edge_cookie_cache_and_205_refresh_work_via_loopback() {
        let (addr, _srv) = spawn_mock_server(5, |idx, req, stream| match idx {
            0 => {
                assert!(req.starts_with("GET /translator"));
                let html = r#"<html><script>IG:"IG_ONE";var params_AbusePreventionHelper = [1700000000,"tok_1",3600000];</script><div data-iid="translator.5023"></div></html>"#;
                write_http_response(stream, "200 OK", &["Content-Type: text/html", "Set-Cookie: MUID=m1; Path=/", "Set-Cookie: _EDGE_S=e1; HttpOnly"], html);
            }
            1 => {
                assert!(req.contains("Cookie: MUID=m1; _EDGE_S=e1"));
                assert!(req.contains("token=tok_1"));
                write_http_response(stream, "200 OK", &["Content-Type: application/json"], r#"{"statusCode":205}"#);
            }
            2 => {
                let html2 = r#"<html><script>IG:"IG_TWO";var params_AbusePreventionHelper = [1700000001,"tok_2",3600000];</script></html>"#;
                write_http_response(stream, "200 OK", &["Set-Cookie: MUID=m2; Path=/"], html2);
            }
            3 => {
                assert!(req.contains("token=tok_2"));
                assert!(req.contains("Cookie: MUID=m2"));
                write_http_response(stream, "200 OK", &["Content-Type: application/json"], r#"[{"detectedLanguage":{"language":"en"},"translations":[{"text":"你好世界","to":"zh-Hans"}]}]"#);
            }
            4 => {
                assert!(req.starts_with("POST /ttranslatev3"));
                assert!(req.contains("IID=translator.5023.2"));
                write_http_response(stream, "200 OK", &["Content-Type: application/json"], r#"[{"translations":[{"text":"缓存命中","to":"zh-Hans"}]}]"#);
            }
            _ => {}
        });

        let cfg = Arc::new(ConfigStore::new());
        let exec = WinHttpSingleEngineExecutor::new(cfg, None);
        exec.set_edge_origins_override(Some(vec![format!("http://{addr}")]));
        let settings = TranslationSettings::default();

        let r1 = exec.translate_single("edge_free", "Hello world", "en", "zh-CN", &settings);
        assert!(r1.success, "r1 failed: {:?}", r1);
        assert_eq!(r1.translated_text, "你好世界");

        let r2 = exec.translate_single("edge_free", "Cache hit", "en", "zh-CN", &settings);
        assert!(r2.success);
        assert_eq!(r2.translated_text, "缓存命中");
    }

    #[test]
    fn regional_llm_dictionary_vlm_and_airgap_end_to_end() {
        let (addr, _srv) = spawn_mock_server(9, |idx, req, stream| {
            match idx {
                    0 => {
                        assert!(req.contains("sign="));
                        write_http_response(stream, "200 OK", &["Content-Type: application/json"], r#"{"error_code":"54003","error_msg":"Invalid Access Limit"}"#);
                    }
                    1 => {
                        assert!(req.contains("signType=v3"));
                        write_http_response(stream, "200 OK", &["Content-Type: application/json"], r#"{"errorCode":"0","translation":["有道译文"],"l":"en2zh-CHS"}"#);
                    }
                    2 => {
                        assert!(req.contains("SignatureMethod=HMAC-SHA1"));
                        write_http_response(stream, "200 OK", &["Content-Type: application/json"], r#"{"Code":"200","Data":{"Translated":"阿里译文"}}"#);
                    }
                    3 => {
                        assert!(req.contains("key=g-api-secret"));
                        write_http_response(stream, "200 OK", &["Content-Type: application/json"], r#"{"data":{"translations":[{"translatedText":"谷歌译文","detectedSourceLanguage":"en"}]}}"#);
                    }
                    4 => {
                        assert!(req.contains("\"stream\":true"));
                        let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"流式\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"译文\"}}]}\n\ndata: [DONE]\n";
                        write_http_response(stream, "200 OK", &["Content-Type: text/event-stream"], sse);
                    }
                    5 => {
                        assert!(req.starts_with("GET /entries/en/serendipity"));
                        let dict_json = r#"[{"word":"serendipity","phonetics":[{"text":"/ˌsɛrənˈdɪpɪti/","audio":"https://example.com/s-us.mp3"}],"meanings":[{"partOfSpeech":"noun","definitions":[{"definition":"Finding good things by luck.","example":"Pure serendipity."}]}]}]"#;
                        write_http_response(stream, "200 OK", &["Content-Type: application/json"], dict_json);
                    }
                    6 => {
                        assert!(req.contains("data:image/png;base64,"));
                        let vlm = r#"{"choices":[{"message":{"content":"{\"lines\":[{\"text\":\"VLM OK\",\"bbox\":[100,200,500,400]}]}"}}]}"#;
                        write_http_response(stream, "200 OK", &["Content-Type: application/json"], vlm);
                    }
                    7 => {
                        assert!(req.starts_with("POST /v1/chat/completions"));
                        assert!(req.contains("data:image/png;base64,iVBORw0KGgo"));
                        let vlm = r#"{"choices":[{"message":{"content":"{\"lines\":[{\"text\":\"Test Line 1\",\"bbox\":[50,100,900,400]},{\"text\":\"Test Line 2\",\"bbox\":[50,500,900,800]}]}"}}]}"#;
                        write_http_response(stream, "200 OK", &["Content-Type: application/json"], vlm);
                    }
                    // 8: Claude Vision 合成图测试 (无 /models 端点直接 POST /v1/messages)
                    8 => {
                        assert!(req.starts_with("POST /v1/messages"));
                        assert!(req.contains("x-api-key: sk-claude-vlm"));
                        let claude_vlm = r#"{"content":[{"type":"text","text":"{\"lines\":[{\"text\":\"Claude OK\",\"bbox\":[0,0,1000,1000]}]}"}]}"#;
                        write_http_response(stream, "200 OK", &["Content-Type: application/json"], claude_vlm);
                    }
                    _ => {}
                }
        });

        let cfg = Arc::new(ConfigStore::new());
        let exec = WinHttpSingleEngineExecutor::new(Arc::clone(&cfg), None);
        let base = format!("http://{addr}");

        let settings = TranslationSettings {
            profiles: vec![
                TranslationProfile {
                    id: "baidu".to_string(),
                    kind: PROVIDER_BAIDU.to_string(),
                    base_url: base.clone(),
                    app_id: "bd_app".to_string(),
                    api_key: "bd_secret_key".to_string(),
                    ..Default::default()
                },
                TranslationProfile {
                    id: "youdao".to_string(),
                    kind: PROVIDER_YOUDAO.to_string(),
                    base_url: base.clone(),
                    app_id: "yd_app".to_string(),
                    api_key: "yd_secret".to_string(),
                    ..Default::default()
                },
                TranslationProfile {
                    id: "ali".to_string(),
                    kind: PROVIDER_ALI_TRANSLATE.to_string(),
                    base_url: base.clone(),
                    app_id: "ali_id".to_string(),
                    api_key: "ali_sec".to_string(),
                    ..Default::default()
                },
                TranslationProfile {
                    id: "gapi".to_string(),
                    kind: PROVIDER_GOOGLE_API.to_string(),
                    base_url: base.clone(),
                    api_key: "g-api-secret".to_string(),
                    ..Default::default()
                },
                TranslationProfile {
                    id: "oai".to_string(),
                    kind: PROVIDER_OPENAI_COMPATIBLE.to_string(),
                    base_url: format!("{base}/v1"),
                    model: "gpt-4o".to_string(),
                    api_key: "sk-oai-secret".to_string(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        let bd = exec.translate_single("baidu", "hi", "en", "zh-CN", &settings);
        assert!(!bd.success);
        assert_eq!(bd.error_code, "rate_limited");
        assert!(!bd.error_detail.contains("bd_secret_key"));

        let yd = exec.translate_single("youdao", "hi", "en", "zh-CN", &settings);
        assert!(yd.success);
        assert_eq!(yd.translated_text, "有道译文");

        let ali = exec.translate_single("ali", "hi", "en", "zh-CN", &settings);
        assert!(ali.success);
        assert_eq!(ali.translated_text, "阿里译文");

        let gapi = exec.translate_single("gapi", "hi", "en", "zh-CN", &settings);
        assert!(gapi.success);
        assert_eq!(gapi.translated_text, "谷歌译文");

        let oai = exec.translate_single("oai", "hi", "en", "zh-CN", &settings);
        assert!(oai.success);
        assert_eq!(oai.translated_text, "流式译文");

        let dict_ep = format!("{base}/entries/en");
        let dict = execute_dictionary_lookup(&cfg, None, "serendipity", Some(&dict_ep), 5_000);
        assert!(dict.success);
        assert_eq!(dict.phonetic_us, "/ˌsɛrənˈdɪpɪti/");

        // VLM OCR + 0..1000 还原
        let vlm_res = execute_vlm_recognize(
            &cfg,
            None,
            &json!({
                "baseUrl": format!("{base}/v1"),
                "apiKey": "sk-vlm-secret",
                "model": "gpt-4o",
                "imageBase64": "AAAA",
                "imageWidth": 1000,
                "imageHeight": 500,
                "structuredRegions": true
            }),
        );
        assert!(vlm_res.success);
        assert!(vlm_res.has_bboxes);
        assert_eq!(vlm_res.lines[0].text, "VLM OK");
        assert_eq!(vlm_res.lines[0].x1, 100);
        assert_eq!(vlm_res.lines[0].y1, 100);
        assert_eq!(vlm_res.lines[0].x2, 500);
        assert_eq!(vlm_res.lines[0].y2, 200);

        let test_res = execute_vlm_test(
            &cfg,
            None,
            &json!({
                "baseUrl": format!("{base}/v1"),
                "apiKey": "sk-vlm-secret",
                "model": "gpt-4o"
            }),
        );
        assert_eq!(test_res["success"], json!(true));
        assert_eq!(test_res["ok"], json!(true));
        assert!(test_res["latencyMs"].as_u64().is_some());
        assert_eq!(test_res["lineCount"], json!(2));
        assert_eq!(test_res["hasBboxes"], json!(true));
        assert_eq!(test_res["recognizedText"], json!("Test Line 1\nTest Line 2"));
        assert_eq!(test_res["model"], json!("gpt-4o"));
        assert!(test_res["errorCode"].is_null());
        assert!(test_res["error"].is_null());

        let claude_test = execute_vlm_test(
            &cfg,
            None,
            &json!({
                "baseUrl": format!("{base}/v1"),
                "apiKey": "sk-claude-vlm",
                "model": "claude-3-5-sonnet",
                "isClaude": true
            }),
        );
        assert_eq!(claude_test["success"], json!(true));
        assert_eq!(claude_test["lineCount"], json!(1));
        assert_eq!(claude_test["recognizedText"], json!("Claude OK"));

        // Airgap 阻断验证
        cfg.set_value("/network/airgapMode", json!(true)).unwrap();
        let blocked = exec.translate_single("gapi", "hi", "en", "zh-CN", &settings);
        assert!(!blocked.success);
        assert_eq!(blocked.error_code, "airgap_blocked");

        let blocked_vlm = execute_vlm_recognize(
            &cfg,
            None,
            &json!({
                "baseUrl": "https://api.openai.com/v1",
                "apiKey": "sk-secret",
                "model": "gpt-4o",
                "imageBase64": "AAAA",
                "fallbackLocal": true
            }),
        );
        assert!(!blocked_vlm.success);
        assert_eq!(blocked_vlm.error_code, "airgap_blocked");
        assert_eq!(blocked_vlm.error.as_deref(), Some("E_AIRGAP_BLOCKED: airgap mode blocks outbound VLM OCR"));
        assert!(blocked_vlm.fallback_recommended);
        let blocked_vlm_json = serde_json::to_value(&blocked_vlm).unwrap();
        assert_eq!(blocked_vlm_json["error"], json!("E_AIRGAP_BLOCKED: airgap mode blocks outbound VLM OCR"));
    }

    #[test]
    fn google_free_claude_gemini_ollama_dict_fallback_and_airgap_loopback_work() {
        let (addr, _srv) = spawn_mock_server(8, |idx, req, stream| {
            match idx {
                    0 => {
                        assert!(req.starts_with("GET /translate_a/single"));
                        assert!(req.contains("client=gtx"));
                        let body = r#"[[["第一段","src",null,null,1]],null,"en"]"#;
                        write_http_response(stream, "200 OK", &["Content-Type: application/json"], body);
                    }
                    1 => {
                        assert!(req.starts_with("GET /translate_a/single"));
                        let body = r#"[[["\n第二段","src",null,null,1]],null,"en"]"#;
                        write_http_response(stream, "200 OK", &["Content-Type: application/json"], body);
                    }
                    2 => {
                        assert!(req.contains("x-api-key: claude-sec"));
                        assert!(req.contains("anthropic-version: 2023-06-01"));
                        let sse = "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"克劳德\"}}\n\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"译文\"}}\n\n";
                        write_http_response(stream, "200 OK", &["Content-Type: text/event-stream"], sse);
                    }
                    3 => {
                        assert!(req.contains("x-goog-api-key: gem-sec"));
                        let sse = "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"双子星\"}]}}]}\n\ndata: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"译文\"}]}}]}\n\n";
                        write_http_response(stream, "200 OK", &["Content-Type: text/event-stream"], sse);
                    }
                    4 => {
                        assert!(req.starts_with("POST /api/chat"));
                        let ndjson = "{\"message\":{\"content\":\"本地\"},\"done\":false}\n{\"message\":{\"content\":\"模型\"},\"done\":true}\n";
                        write_http_response(stream, "200 OK", &["Content-Type: application/x-ndjson"], ndjson);
                    }
                    5 => {
                        assert!(req.starts_with("GET /entries/en/neologism"));
                        write_http_response(stream, "404 Not Found", &["Content-Type: application/json"], r#"{"title":"No Definitions Found"}"#);
                    }
                    6 => {
                        assert!(req.contains("neologism"));
                        let oai = r#"{"choices":[{"message":{"content":"{\"phoneticUs\":\"/niˈɑːlədʒɪzəm/\",\"phoneticUk\":\"/niːˈɒlədʒɪzəm/\",\"forms\":[\"neologisms\"],\"meanings\":[{\"partOfSpeech\":\"noun\",\"definitions\":[\"A newly coined word.\"],\"examples\":[\"Tech creates neologisms.\"]}]}"}}]}"#;
                        write_http_response(stream, "200 OK", &["Content-Type: application/json"], oai);
                    }
                    // 7: WinHttpLlmExecutor SSE completion
                    7 => {
                        let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"{\\\"steps\\\":[\\\"Step1\\\"]}\"}}]}\n\ndata: [DONE]\n";
                        write_http_response(stream, "200 OK", &["Content-Type: text/event-stream"], sse);
                    }
                    _ => {}
                }
        });

        let cfg = Arc::new(ConfigStore::new());
        let exec = WinHttpSingleEngineExecutor::new(Arc::clone(&cfg), None);
        let base = format!("http://{addr}");
        exec.set_google_free_url_override(Some(format!("{base}/translate_a/single")));

        // 构造 > 3800 字符长文本以触发 google_free 分块 + T3K_SEG_91827 哨兵切分
        let long_a = "A".repeat(2500);
        let long_b = "B".repeat(2500);
        let long_text = format!("{long_a}\n{long_b}");
        let gf = exec.translate_single("google_free", &long_text, "en", "zh-CN", &TranslationSettings::default());
        assert!(gf.success, "gf failed: {:?}", gf);
        assert_eq!(gf.translated_text, "第一段\n第二段");

        let settings = TranslationSettings {
            profiles: vec![
                TranslationProfile {
                    id: "claude_p".to_string(),
                    kind: PROVIDER_CLAUDE.to_string(),
                    base_url: format!("{base}/v1"),
                    model: "claude-3-5-haiku-latest".to_string(),
                    api_key: "claude-sec".to_string(),
                    ..Default::default()
                },
                TranslationProfile {
                    id: "gem_p".to_string(),
                    kind: PROVIDER_GEMINI.to_string(),
                    base_url: format!("{base}/v1beta"),
                    model: "gemini-2.0-flash".to_string(),
                    api_key: "gem-sec".to_string(),
                    ..Default::default()
                },
                TranslationProfile {
                    id: "ollama_p".to_string(),
                    kind: PROVIDER_OLLAMA.to_string(),
                    base_url: base.clone(),
                    model: "qwen2.5:7b".to_string(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        let cl = exec.translate_single("claude_p", "hello", "en", "zh-CN", &settings);
        assert!(cl.success, "cl failed: {:?}", cl);
        assert_eq!(cl.translated_text, "克劳德译文");

        let gm = exec.translate_single("gem_p", "hello", "en", "zh-CN", &settings);
        assert!(gm.success, "gm failed: {:?}", gm);
        assert_eq!(gm.translated_text, "双子星译文");

        // 断网模式下开启 allowLoopbackInAirgap 放行本地 Ollama
        cfg.set_value("/network/airgapMode", json!(true)).unwrap();
        cfg.set_value("/network/allowLoopbackInAirgap", json!(true)).unwrap();
        let ol = exec.translate_single("ollama_p", "hello", "en", "zh-CN", &settings);
        assert!(ol.success, "ol failed: {:?}", ol);
        assert_eq!(ol.translated_text, "本地模型");

        // 恢复非断网模式，验证词典 404 -> LLM JSON 兜底
        cfg.set_value("/network/airgapMode", json!(false)).unwrap();
        cfg.set_value(
            "/translate/profiles",
            json!([{
                "id": "oai_dict",
                "kind": "openai_compatible",
                "baseUrl": format!("{base}/v1"),
                "model": "gpt-4o-mini",
                "apiKey": "sk-dict-key",
                "enabled": true,
                "priority": 1
            }]),
        )
        .unwrap();
        cfg.set_value("/translate/activeProfileId", json!("oai_dict")).unwrap();

        let dict_fb = execute_dictionary_lookup(
            &cfg,
            None,
            "neologism",
            Some(&format!("{base}/entries/en")),
            5_000,
        );
        assert!(dict_fb.success, "dict fallback failed: {:?}", dict_fb);
        assert_eq!(dict_fb.source, "ai_fallback");
        assert_eq!(dict_fb.phonetic_us, "/niˈɑːlədʒɪzəm/");
        assert_eq!(dict_fb.forms, vec!["neologisms"]);

        // WinHttpLlmExecutor SSE 流式测试
        let llm_exec = WinHttpLlmExecutor::new(Arc::clone(&cfg), None);
        let tr_settings = load_settings_from_store(&cfg);
        let spec = select_best_llm_profile(&tr_settings);
        assert!(spec.available);
        let llm_res = llm_exec.complete(&spec, "sys", "usr");
        assert!(llm_res.success, "llm failed: {:?}", llm_res);
        assert_eq!(llm_res.raw_text, r#"{"steps":["Step1"]}"#);
    }
}
