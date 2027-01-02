use super::*;

// ── 12-16. LLM 引擎协议（Gemini / Ollama / OpenAI / Index-Translate / Claude）──

/// 规范化 Google Gemini `generateContent` / `streamGenerateContent` URL（严禁在查询串拼接 `key=`，密钥统一走 `x-goog-api-key` 请求头）。
pub fn normalize_gemini_generate_url(
    base_url: &str,
    model: &str,
    _api_key: &str,
    stream: bool,
) -> Option<String> {
    let base = if base_url.trim().is_empty() {
        DEFAULT_GEMINI_BASE_URL
    } else {
        base_url.trim()
    }
    .trim_end_matches('/');
    let low = base.to_ascii_lowercase();
    if !(low.starts_with("https://") || low.starts_with("http://")) {
        return None;
    }
    let clean_model = if model.trim().is_empty() {
        crate::constants::DEFAULT_GEMINI_MODEL
    } else {
        model.trim()
    };
    let method = if stream {
        "streamGenerateContent?alt=sse"
    } else {
        "generateContent"
    };
    let url = if low.contains(":generatecontent") || low.contains(":streamgeneratecontent") {
        base.to_string()
    } else if low.ends_with("/v1beta") || low.ends_with("/v1") {
        format!("{base}/models/{clean_model}:{method}")
    } else {
        format!("{base}/v1beta/models/{clean_model}:{method}")
    };
    Some(url)
}

pub fn build_gemini_translate_request(
    base_url: &str,
    model: &str,
    api_key: &str,
    system_prompt: &str,
    user_prompt: &str,
    stream: bool,
    timeout_ms: i32,
) -> Result<ProviderHttpRequest, (String, String)> {
    let key = api_key.trim();
    let full_url = normalize_gemini_generate_url(base_url, model, key, stream).ok_or_else(|| {
        (
            "invalid_endpoint".to_string(),
            "Invalid Gemini endpoint URL".to_string(),
        )
    })?;
    parse_safe_endpoint_url(&full_url, true)
        .map_err(|e| ("invalid_endpoint".to_string(), e))?;
    if key.is_empty() && !is_loopback_http_url(&full_url) {
        return Err((
            "missing_api_key".to_string(),
            "Gemini API key is required".to_string(),
        ));
    }

    let body = json!({
        "systemInstruction": {
            "parts": [{ "text": system_prompt }]
        },
        "contents": [{
            "role": "user",
            "parts": [{ "text": user_prompt }]
        }],
        "generationConfig": {
            "temperature": 0.1
        }
    });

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
    if !key.is_empty() {
        headers.push(("x-goog-api-key".to_string(), key.to_string()));
    }

    Ok(ProviderHttpRequest {
        method: "POST".to_string(),
        url: full_url,
        headers,
        body: body.to_string(),
        timeout_ms: timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
    })
}

pub fn parse_gemini_response(body: &str) -> Result<String, String> {
    let doc: Value =
        serde_json::from_str(body).map_err(|_| "gemini_invalid_json".to_string())?;
    let Some(parts) = doc
        .pointer("/candidates/0/content/parts")
        .and_then(Value::as_array)
    else {
        return Err("gemini_missing_candidates".to_string());
    };
    let mut text = String::new();
    for p in parts {
        if let Some(t) = p.get("text").and_then(Value::as_str) {
            text.push_str(t);
        }
    }
    if text.trim().is_empty() {
        return Err("gemini_empty_text".to_string());
    }
    Ok(text)
}

pub fn parse_gemini_sse_line(line: &str) -> Option<String> {
    let trimmed = line.trim();
    let payload = trimmed.strip_prefix("data:")?.trim();
    if payload.is_empty() || payload == "[DONE]" {
        return None;
    }
    let doc: Value = serde_json::from_str(payload).ok()?;
    let parts = doc.pointer("/candidates/0/content/parts")?.as_array()?;
    let mut out = String::new();
    for p in parts {
        if let Some(t) = p.get("text").and_then(Value::as_str) {
            out.push_str(t);
        }
    }
    if out.is_empty() { None } else { Some(out) }
}

/// 规范化 Ollama Chat URL（支持原生 `/api/chat` 与 `/v1/chat/completions`）。
pub fn normalize_ollama_chat_url(base_url: &str) -> Option<(String, bool)> {
    let base = if base_url.trim().is_empty() {
        DEFAULT_OLLAMA_BASE_URL
    } else {
        base_url.trim()
    }
    .trim_end_matches('/');
    let low = base.to_ascii_lowercase();
    if !(low.starts_with("https://") || low.starts_with("http://")) {
        return None;
    }
    if low.ends_with("/chat/completions") {
        Some((base.to_string(), true))
    } else if low.ends_with("/v1") {
        Some((format!("{base}/chat/completions"), true))
    } else if low.ends_with("/api/chat") {
        Some((base.to_string(), false))
    } else {
        Some((format!("{base}/api/chat"), false))
    }
}

pub fn build_ollama_translate_request(
    base_url: &str,
    model: &str,
    api_key: &str,
    system_prompt: &str,
    user_prompt: &str,
    stream: bool,
    timeout_ms: i32,
) -> Result<(ProviderHttpRequest, bool), (String, String)> {
    let (full_url, is_openai_compat) = normalize_ollama_chat_url(base_url).ok_or_else(|| {
        (
            "invalid_endpoint".to_string(),
            "Invalid Ollama endpoint URL".to_string(),
        )
    })?;
    parse_safe_endpoint_url(&full_url, true)
        .map_err(|e| ("invalid_endpoint".to_string(), e))?;
    let clean_model = if model.trim().is_empty() {
        crate::constants::DEFAULT_OLLAMA_MODEL
    } else {
        model.trim()
    };

    let body = if is_openai_compat {
        json!({
            "model": clean_model,
            "temperature": 0.1,
            "stream": stream,
            "messages": [
                { "role": "system", "content": system_prompt },
                { "role": "user", "content": user_prompt }
            ]
        })
    } else {
        json!({
            "model": clean_model,
            "stream": stream,
            "options": { "temperature": 0.1 },
            "messages": [
                { "role": "system", "content": system_prompt },
                { "role": "user", "content": user_prompt }
            ]
        })
    };

    let mut headers = vec![(
        "Content-Type".to_string(),
        "application/json; charset=utf-8".to_string(),
    )];
    if !api_key.trim().is_empty() {
        headers.push((
            "Authorization".to_string(),
            format!("Bearer {}", api_key.trim()),
        ));
    }

    Ok((
        ProviderHttpRequest {
            method: "POST".to_string(),
            url: full_url,
            headers,
            body: body.to_string(),
            timeout_ms: timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
        },
        is_openai_compat,
    ))
}

pub fn parse_ollama_ndjson_line(line: &str) -> Option<(String, bool)> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let doc: Value = serde_json::from_str(trimmed).ok()?;
    let done = doc.get("done").and_then(Value::as_bool).unwrap_or(false);
    let piece = doc
        .pointer("/message/content")
        .and_then(Value::as_str)
        .or_else(|| doc.get("response").and_then(Value::as_str))
        .unwrap_or_default()
        .to_string();
    Some((piece, done))
}

pub fn parse_ollama_response(body: &str) -> Result<String, String> {
    let doc: Value =
        serde_json::from_str(body).map_err(|_| "ollama_invalid_json".to_string())?;
    if let Some(txt) = doc
        .pointer("/message/content")
        .and_then(Value::as_str)
        .or_else(|| doc.pointer("/choices/0/message/content").and_then(Value::as_str))
        .or_else(|| doc.get("response").and_then(Value::as_str))
    {
        return Ok(txt.to_string());
    }
    Err("ollama_missing_content".to_string())
}

pub fn parse_openai_single_response(body: &str) -> Result<String, String> {
    let doc: Value =
        serde_json::from_str(body).map_err(|_| "openai_invalid_json".to_string())?;
    let Some(content) = doc
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
    else {
        return Err("openai_missing_content".to_string());
    };
    Ok(strip_think_and_fences(content))
}

pub fn parse_claude_single_response(body: &str) -> Result<String, String> {
    let doc: Value =
        serde_json::from_str(body).map_err(|_| "claude_invalid_json".to_string())?;
    if let Some(err_obj) = doc.get("error").and_then(Value::as_object) {
        let msg = err_obj
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("claude_api_error");
        return Err(msg.to_string());
    }
    let Some(blocks) = doc.get("content").and_then(Value::as_array) else {
        return Err("claude_missing_content".to_string());
    };
    let mut merged = String::new();
    for blk in blocks {
        if blk.get("type").and_then(Value::as_str) == Some("text")
            && let Some(t) = blk.get("text").and_then(Value::as_str)
            && !t.is_empty()
        {
            if !merged.is_empty() {
                merged.push('\n');
            }
            merged.push_str(t);
        }
    }
    if merged.trim().is_empty() {
        return Err("claude_empty_content".to_string());
    }
    Ok(strip_think_and_fences(&merged))
}

pub fn parse_claude_sse_line(line: &str) -> Option<String> {
    let trimmed = line.trim();
    let payload = trimmed.strip_prefix("data:")?.trim();
    if payload.is_empty() || payload == "[DONE]" {
        return None;
    }
    let doc: Value = serde_json::from_str(payload).ok()?;
    if doc.get("type").and_then(Value::as_str) == Some("content_block_delta")
        && doc.pointer("/delta/type").and_then(Value::as_str) == Some("text_delta")
    {
        return doc
            .pointer("/delta/text")
            .and_then(Value::as_str)
            .map(str::to_string);
    }
    None
}

/// 剥离 `<think>...</think>` 与最外层代码块围栏，保留纯文本译文；若含 `{"translations":...}` 尝试解包首条。
pub fn strip_think_and_fences(raw: &str) -> String {
    let mut text = raw.trim().to_string();
    loop {
        let lower = text.to_ascii_lowercase();
        let Some(open) = lower.find("<think>") else {
            break;
        };
        if let Some(close_rel) = lower[open + 7..].find("</think>") {
            text.replace_range(open..open + 7 + close_rel + 8, "");
        } else {
            text.truncate(open);
            break;
        }
    }
    let mut plain = text.trim().to_string();
    if plain.starts_with("```")
        && let Some(nl) = plain.find('\n')
    {
        let inner = &plain[nl + 1..];
        if let Some(close_fence) = inner.rfind("```") {
            plain = inner[..close_fence].trim().to_string();
        }
    }
    if plain.starts_with('{') && plain.contains("\"translations\"") {
        let extracted = extract_json_payload(&plain);
        if let Ok(doc) = serde_json::from_str::<Value>(&extracted)
            && let Some(first) = doc
                .pointer("/translations/0/text")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
        {
            return first.to_string();
        }
    }
    plain
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gemini_url_omits_query_key_and_request_uses_x_goog_api_key_header_only() {
        let fake_gkey = concat!("AIza", "SySecretKey999");
        let url_unary = normalize_gemini_generate_url(
            "https://generativelanguage.googleapis.com/v1beta",
            "gemini-2.0-flash",
            fake_gkey,
            false,
        )
        .unwrap();
        assert_eq!(
            url_unary,
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.0-flash:generateContent"
        );
        assert!(!url_unary.contains("key="));

        let url_stream = normalize_gemini_generate_url(
            "https://generativelanguage.googleapis.com/v1beta",
            "gemini-2.0-flash",
            fake_gkey,
            true,
        )
        .unwrap();
        assert_eq!(
            url_stream,
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.0-flash:streamGenerateContent?alt=sse"
        );
        assert!(!url_stream.contains("key="));

        let req = build_gemini_translate_request(
            "https://generativelanguage.googleapis.com/v1beta",
            "gemini-2.0-flash",
            fake_gkey,
            "sys",
            "hello",
            true,
            10_000,
        )
        .unwrap();
        assert!(!req.url.contains(fake_gkey));
        assert!(!req.url.contains("key="));
        assert!(
            req.headers
                .iter()
                .any(|(k, v)| k == "x-goog-api-key" && v == fake_gkey)
        );
    }

    #[test]
    fn gemini_and_ollama_builders_enforce_safe_endpoint_url() {
        let fake_gkey = concat!("AIza", "SySecretKey999");
        let bad_gem = build_gemini_translate_request(
            "http://api.example.com/v1beta",
            "gemini-2.0-flash",
            fake_gkey,
            "sys",
            "hello",
            false,
            10_000,
        )
        .unwrap_err();
        assert_eq!(bad_gem.0, "invalid_endpoint");

        let bad_ssrf = build_gemini_translate_request(
            "https://169.254.169.254/v1beta",
            "gemini-2.0-flash",
            fake_gkey,
            "sys",
            "hello",
            false,
            10_000,
        )
        .unwrap_err();
        assert_eq!(bad_ssrf.0, "invalid_endpoint");

        let bad_ollama = build_ollama_translate_request(
            "http://169.254.169.254:11434",
            "qwen2.5:7b",
            "",
            "sys",
            "hello",
            false,
            10_000,
        )
        .unwrap_err();
        assert_eq!(bad_ollama.0, "invalid_endpoint");
    }
}

