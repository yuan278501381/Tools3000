use std::io::Read;

use super::*;

/// VLM 识图允许的最大单张图片字节数上限（16 MiB，读取文件前与 Base64 解码后双重校验）。
pub const MAX_VLM_IMAGE_BYTES: usize = 16 * 1024 * 1024;

/// 提取 HTTP/HTTPS URL 的标准化 Origin `(scheme_lower, host_lower, port)`（缺省端口按 80/443 补齐）。
///
/// 拒绝空白、控制字符、非 http/https 协议、userinfo (`@`) 混淆、非法端口与空主机。
pub fn extract_url_origin(url: &str) -> Option<(String, String, u16)> {
    let trimmed = url.trim();
    if trimmed.is_empty()
        || trimmed
            .bytes()
            .any(|b| b <= 0x20 || b == 0x7F)
    {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let (scheme, default_port, rest) = if let Some(r) = lower.strip_prefix("https://") {
        ("https".to_string(), 443u16, r)
    } else {
        let r = lower.strip_prefix("http://")?;
        ("http".to_string(), 80u16, r)
    };
    let authority = rest.split(['/', '?', '#', '\\']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let (host, port) = if authority.starts_with('[') {
        let end_b = authority.find(']')?;
        let inner = &authority[1..end_b];
        if inner.is_empty() {
            return None;
        }
        let host = authority[..=end_b].to_string();
        let tail = &authority[end_b + 1..];
        let port = if tail.is_empty() {
            default_port
        } else {
            let p_str = tail.strip_prefix(':')?;
            if p_str.is_empty() || !p_str.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let p = p_str.parse::<u16>().ok()?;
            if p == 0 {
                return None;
            }
            p
        };
        (host, port)
    } else if let Some((h, p_str)) = authority.split_once(':') {
        if h.is_empty()
            || p_str.is_empty()
            || p_str.contains(':')
            || !p_str.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let p = p_str.parse::<u16>().ok()?;
        if p == 0 {
            return None;
        }
        (h.to_string(), p)
    } else {
        (authority.to_string(), default_port)
    };
    if host.is_empty() {
        return None;
    }
    Some((scheme, host, port))
}

/// 校验字节流是否匹配允许的图片容器魔数及最小合法容器头长度（PNG / JPEG / WebP / GIF87a / GIF89a / BMP）。
pub fn is_supported_vlm_image_bytes(bytes: &[u8]) -> bool {
    // PNG: 8B 签名 + 25B IHDR 块头与数据（总长 >= 33B，含 [0,0,0,13] + "IHDR"）
    if bytes.len() >= 33
        && bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A])
        && bytes[8..12] == [0, 0, 0, 13]
        && &bytes[12..16] == b"IHDR"
    {
        return true;
    }
    // JPEG: FF D8 FF + 合法段标记，且至少包含基础头长度（>= 16B）
    if bytes.len() >= 16
        && bytes.starts_with(&[0xFF, 0xD8, 0xFF])
        && bytes[3] != 0x00
        && bytes[3] != 0xFF
    {
        return true;
    }
    // WebP: RIFF....WEBP + 至少 4B 子块 FourCC（>= 16B）
    if bytes.len() >= 16 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return true;
    }
    // GIF: GIF87a / GIF89a + 7B Logical Screen Descriptor + >= 1B 数据/结束符（>= 14B）
    if bytes.len() >= 14 && (&bytes[0..6] == b"GIF87a" || &bytes[0..6] == b"GIF89a") {
        return true;
    }
    // BMP: "BM" + 14B FILEHEADER + >= 12B DIB 头（>= 26B 且 DIB header size >= 12）
    if bytes.len() >= 26 && &bytes[0..2] == b"BM" {
        let dib_size = u32::from_le_bytes([bytes[14], bytes[15], bytes[16], bytes[17]]);
        if dib_size >= 12 {
            return true;
        }
    }
    false
}

fn strip_optional_image_data_url_prefix(raw: &str) -> Result<&str, &'static str> {
    let trimmed = raw.trim();
    if trimmed.len() >= 5 && trimmed[..5].eq_ignore_ascii_case("data:") {
        let Some((meta, payload)) = trimmed.split_once(',') else {
            return Err("malformed data URL in imageBase64");
        };
        let meta_low = meta.to_ascii_lowercase();
        if !meta_low.starts_with("data:image/") || !meta_low.ends_with(";base64") {
            return Err("unsupported data URL media type in imageBase64");
        }
        return Ok(payload.trim());
    }
    Ok(trimmed)
}

fn decode_and_validate_vlm_image_base64(raw: &str) -> Result<Vec<u8>, (&'static str, String)> {
    let payload = strip_optional_image_data_url_prefix(raw)
        .map_err(|msg| ("invalid_image_format", msg.to_string()))?;
    if payload.is_empty() {
        return Err(("invalid_image_format", "empty imageBase64 payload".to_string()));
    }

    let non_ws_len = payload.bytes().filter(|b| !b.is_ascii_whitespace()).count();
    let max_b64_chars = MAX_VLM_IMAGE_BYTES.div_ceil(3) * 4 + 4;
    if non_ws_len > max_b64_chars {
        return Err((
            "image_too_large",
            format!("encoded image exceeds {} bytes limit", MAX_VLM_IMAGE_BYTES),
        ));
    }

    let mut out = Vec::with_capacity((non_ws_len / 4) * 3 + 3);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    let mut data_chars: usize = 0;
    let mut pad_count: usize = 0;
    let mut seen_padding = false;

    for b in payload.bytes() {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'=' {
            seen_padding = true;
            pad_count += 1;
            if pad_count > 2 {
                return Err(("invalid_image_format", "invalid base64 padding".to_string()));
            }
            continue;
        }
        if seen_padding {
            return Err(("invalid_image_format", "unexpected character after base64 padding".to_string()));
        }
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return Err(("invalid_image_format", "invalid base64 character in imageBase64".to_string())),
        };
        data_chars += 1;
        buf = (buf << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            if out.len() >= MAX_VLM_IMAGE_BYTES {
                return Err((
                    "image_too_large",
                    format!("decoded image exceeds {} bytes limit", MAX_VLM_IMAGE_BYTES),
                ));
            }
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }

    if out.is_empty()
        || data_chars % 4 == 1
        || (seen_padding && !(data_chars + pad_count).is_multiple_of(4))
    {
        return Err(("invalid_image_format", "invalid base64 image length".to_string()));
    }
    if out.len() > MAX_VLM_IMAGE_BYTES {
        return Err((
            "image_too_large",
            format!("decoded image exceeds {} bytes limit", MAX_VLM_IMAGE_BYTES),
        ));
    }
    if !is_supported_vlm_image_bytes(&out) {
        return Err((
            "invalid_image_format",
            "unsupported image container magic bytes (expected PNG/JPEG/WebP/GIF/BMP)".to_string(),
        ));
    }
    Ok(out)
}

fn read_and_validate_vlm_image_file(img_path: &str) -> Result<Vec<u8>, (&'static str, String)> {
    let meta = std::fs::metadata(img_path)
        .map_err(|err| ("image_read_failed", format!("failed to read image: {err}")))?;
    if !meta.is_file() {
        return Err(("image_read_failed", "imagePath is not a regular file".to_string()));
    }
    if meta.len() > MAX_VLM_IMAGE_BYTES as u64 {
        return Err((
            "image_too_large",
            format!("image file exceeds {} bytes limit", MAX_VLM_IMAGE_BYTES),
        ));
    }
    let file = std::fs::File::open(img_path)
        .map_err(|err| ("image_read_failed", format!("failed to read image: {err}")))?;
    let mut bytes = Vec::with_capacity((meta.len() as usize).min(MAX_VLM_IMAGE_BYTES));
    file.take((MAX_VLM_IMAGE_BYTES as u64) + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| ("image_read_failed", format!("failed to read image: {err}")))?;
    if bytes.len() > MAX_VLM_IMAGE_BYTES {
        return Err((
            "image_too_large",
            format!("image file exceeds {} bytes limit", MAX_VLM_IMAGE_BYTES),
        ));
    }
    if !is_supported_vlm_image_bytes(&bytes) {
        return Err((
            "invalid_image_format",
            "unsupported image container magic bytes (expected PNG/JPEG/WebP/GIF/BMP)".to_string(),
        ));
    }
    Ok(bytes)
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

/// 将历史明文 `/ocr/customVlmApiKey` 自动迁移加密至 `/ocr/customVlmApiKeyEnc` 并删除明文键。
pub fn migrate_legacy_vlm_api_key(config: &ConfigStore) {
    let Some(legacy_val) = config.get_value("/ocr/customVlmApiKey") else {
        return;
    };
    let legacy_raw = legacy_val.as_str().map(str::trim).unwrap_or("");
    if !legacy_raw.is_empty() {
        let enc_existing = config.get_or("/ocr/customVlmApiKeyEnc", String::new());
        if enc_existing.trim().is_empty() {
            let plain = unprotect_secret_from_storage(legacy_raw);
            if !plain.trim().is_empty() {
                let protected = protect_secret_for_storage(plain.trim());
                if !protected.is_empty() {
                    let _ = config.set_value("/ocr/customVlmApiKeyEnc", json!(protected));
                }
            }
        }
    }
    let _ = config.remove("/ocr/customVlmApiKey");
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
    let persisted_base_url = cfg.base_url.clone();

    let explicit_base_url = payload
        .get("baseUrl")
        .or_else(|| payload.get("customVlmBaseUrl"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let explicit_api_key = payload
        .get("apiKey")
        .or_else(|| payload.get("customVlmApiKey"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let clear_key = payload.get("clearApiKey").and_then(Value::as_bool).unwrap_or(false)
        || payload.get("clearCustomVlmApiKey").and_then(Value::as_bool).unwrap_or(false);

    if let Some(ref new_base) = explicit_base_url {
        cfg.base_url = new_base.clone();
        if !clear_key && explicit_api_key.is_none() {
            let prev_origin = extract_url_origin(&persisted_base_url);
            let new_origin = extract_url_origin(new_base);
            if prev_origin != new_origin || new_origin.is_none() {
                cfg.api_key.clear();
            }
        }
    }
    if clear_key {
        cfg.api_key.clear();
    } else if let Some(ref k) = explicit_api_key {
        cfg.api_key = k.clone();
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
                cfg.base_url = best.full_url.clone();
                cfg.is_claude = best.is_claude;
            }
            if cfg.api_key.trim().is_empty() && !clear_key {
                let target_origin = extract_url_origin(&cfg.base_url);
                let best_origin = extract_url_origin(&best.full_url);
                if target_origin.is_some() && target_origin == best_origin {
                    cfg.api_key = best.api_key;
                }
            }
            if cfg.model.trim().is_empty() {
                cfg.model = if !tr_settings.vlm_ocr_model.trim().is_empty() {
                    tr_settings.vlm_ocr_model.clone()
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
    migrate_legacy_vlm_api_key(config);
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

    let image_bytes = if let Some(b64) = payload
        .get("imageBase64")
        .or_else(|| payload.get("base64Png"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        match decode_and_validate_vlm_image_base64(b64) {
            Ok(bytes) => bytes,
            Err((code, detail)) => return vlm_err("", code, detail, cfg.fallback_local, started),
        }
    } else if let Some(img_path) = payload
        .get("imagePath")
        .or_else(|| payload.get("path"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        match read_and_validate_vlm_image_file(img_path) {
            Ok(bytes) => bytes,
            Err((code, detail)) => return vlm_err("", code, detail, cfg.fallback_local, started),
        }
    } else {
        return vlm_err("", "empty_input", "imageBase64 or imagePath is required", cfg.fallback_local, started);
    };
    let base64_png = encode_base64_standard(&image_bytes);

    if cfg.base_url.trim().is_empty() {
        return vlm_err("", "missing_base_url", "Custom VLM baseUrl is not configured", cfg.fallback_local, started);
    }
    if is_keyless_public_openai_url(&cfg.base_url) {
        return vlm_err("", "vlm_model_required", "Index-Translate is text-only and does not support vision OCR", cfg.fallback_local, started);
    }

    let full_url = if cfg.is_claude {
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
    if parse_safe_endpoint_url(&full_url, true).is_err() {
        return vlm_err("", "invalid_base_url", "Unsafe or invalid VLM endpoint URL", cfg.fallback_local, started);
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
pub(crate) fn build_synthetic_test_png_base64() -> String {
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
    migrate_legacy_vlm_api_key(config);
    let cfg = resolve_vlm_config(config, payload);
    let base_url = cfg.base_url.trim().trim_end_matches('/').to_string();
    let model = cfg.model.trim().to_string();

    let mut synth = payload.clone();
    if let Some(obj) = synth.as_object_mut() {
        obj.entry("imageBase64".to_string()).or_insert_with(|| json!(build_synthetic_test_png_base64()));
        obj.entry("imageWidth".to_string()).or_insert_with(|| json!(8));
        obj.entry("imageHeight".to_string()).or_insert_with(|| json!(8));
        obj.entry("structuredRegions".to_string()).or_insert_with(|| json!(true));
        obj.entry("timeoutMs".to_string()).or_insert_with(|| json!(15_000));
    }
    if model.is_empty() {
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

