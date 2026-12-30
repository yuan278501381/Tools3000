use super::*;

// ── 5. 百度翻译 (MD5) ────────────────────────────────────────────────────────

pub fn compute_baidu_sign(app_id: &str, query: &str, salt: &str, secret_key: &str) -> String {
    let raw = format!("{app_id}{query}{salt}{secret_key}");
    md5_hex_lower(raw.as_bytes())
}

pub fn build_baidu_request(
    query: &str,
    source_lang: &str,
    target_lang: &str,
    profile: &TranslationProfile,
    salt: &str,
    timeout_ms: i32,
) -> Result<ProviderHttpRequest, (String, String)> {
    let (app_id, secret_key) = (profile.app_id.trim(), profile.api_key.trim());
    if app_id.is_empty() || secret_key.is_empty() {
        return Err(p_err("missing_api_key", "Baidu Translate requires both AppID and SecretKey"));
    }
    let base = if profile.base_url.trim().is_empty() { DEFAULT_BAIDU_BASE_URL } else { profile.base_url.trim() };
    let ep = parse_safe_endpoint_url(base, true).map_err(|e| p_err("invalid_endpoint", e))?;
    let from_code = if source_lang.trim().is_empty() || source_lang.eq_ignore_ascii_case("auto") {
        "auto".to_string()
    } else {
        to_baidu_lang_code(source_lang)
    };
    let to_code = to_baidu_lang_code(target_lang);
    let sign = compute_baidu_sign(app_id, query, salt, secret_key);
    let body = format!(
        "q={}&from={}&to={}&appid={}&salt={}&sign={}",
        percent_encode_utf8(query), percent_encode_utf8(&from_code), percent_encode_utf8(&to_code),
        percent_encode_utf8(app_id), percent_encode_utf8(salt), sign
    );
    Ok(ProviderHttpRequest {
        method: "POST".into(),
        url: ep.normalized_url,
        headers: form_headers(),
        body,
        timeout_ms: timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
    })
}

pub fn parse_baidu_response(body: &str) -> Result<(Vec<String>, String), (String, String)> {
    let doc: Value = serde_json::from_str(body).map_err(|_| p_err("invalid_response", "baidu_invalid_json"))?;
    if let Some(code_val) = doc.get("error_code").filter(|v| !v.is_null()) {
        let code = code_val.as_str().map(str::to_string).unwrap_or_else(|| code_val.to_string());
        if !code.is_empty() && code != "52000" {
            let err_code = match code.as_str() {
                "54003" | "54005" => "rate_limited",
                "52003" | "54000" | "54001" | "54004" | "58000" | "58002" => "auth_failed",
                "58001" => "unsupported_language",
                _ => "http_error",
            };
            return Err(p_err(err_code, format!("baidu_err_{code}")));
        }
    }
    let arr = doc.get("trans_result").and_then(Value::as_array)
        .filter(|a| !a.is_empty())
        .ok_or_else(|| p_err("invalid_response", "baidu_missing_trans_result"))?;
    let detected = doc.get("from").and_then(Value::as_str).map(canonicalize_language_code).unwrap_or_default();
    let mut lines = Vec::with_capacity(arr.len());
    for item in arr {
        let dst = item.get("dst").and_then(Value::as_str)
            .ok_or_else(|| p_err("invalid_response", "baidu_invalid_item"))?;
        lines.push(dst.to_string());
    }
    Ok((lines, detected))
}

// ── 6. 有道智云 v3 (SHA256) ──────────────────────────────────────────────────

/// 计算有道 v3 `input` 摘要字段（超过 20 字符取首 10 + 字符长度 + 尾 10）。
pub fn compute_youdao_input(q: &str) -> String {
    let chars: Vec<char> = q.chars().collect();
    if chars.len() <= 20 {
        q.to_string()
    } else {
        let head: String = chars[..10].iter().collect();
        let tail: String = chars[chars.len() - 10..].iter().collect();
        format!("{head}{}{tail}", chars.len())
    }
}

/// 计算有道 v3 SHA256 签名：`SHA256(appKey + input + salt + curtime + appSecret)`。
pub fn compute_youdao_sign(
    app_key: &str,
    q: &str,
    salt: &str,
    curtime: &str,
    app_secret: &str,
) -> String {
    let input = compute_youdao_input(q);
    let raw = format!("{app_key}{input}{salt}{curtime}{app_secret}");
    sha256_hex_lower(raw.as_bytes())
}

pub fn build_youdao_request(
    query: &str,
    source_lang: &str,
    target_lang: &str,
    profile: &TranslationProfile,
    salt: &str,
    unix_timestamp: i64,
    timeout_ms: i32,
) -> Result<ProviderHttpRequest, (String, String)> {
    let (app_key, app_secret) = (profile.app_id.trim(), profile.api_key.trim());
    if app_key.is_empty() || app_secret.is_empty() {
        return Err(p_err("missing_api_key", "Youdao Translate requires both appKey and appSecret"));
    }
    let base = if profile.base_url.trim().is_empty() { DEFAULT_YOUDAO_BASE_URL } else { profile.base_url.trim() };
    let ep = parse_safe_endpoint_url(base, true).map_err(|e| p_err("invalid_endpoint", e))?;
    let from_code = if source_lang.trim().is_empty() || source_lang.eq_ignore_ascii_case("auto") {
        "auto".to_string()
    } else {
        to_youdao_lang_code(source_lang)
    };
    let to_code = to_youdao_lang_code(target_lang);
    let curtime = unix_timestamp.to_string();
    let sign = compute_youdao_sign(app_key, query, salt, &curtime, app_secret);
    let body = format!(
        "q={}&from={}&to={}&appKey={}&salt={}&sign={}&signType=v3&curtime={}",
        percent_encode_utf8(query), percent_encode_utf8(&from_code), percent_encode_utf8(&to_code),
        percent_encode_utf8(app_key), percent_encode_utf8(salt), sign, curtime
    );
    Ok(ProviderHttpRequest {
        method: "POST".into(),
        url: ep.normalized_url,
        headers: form_headers(),
        body,
        timeout_ms: timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
    })
}

pub fn parse_youdao_response(body: &str) -> Result<(Vec<String>, String), (String, String)> {
    let doc: Value = serde_json::from_str(body).map_err(|_| p_err("invalid_response", "youdao_invalid_json"))?;
    let code = doc
        .get("errorCode")
        .filter(|v| !v.is_null())
        .map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()))
        .unwrap_or_default();
    if !code.is_empty() && code != "0" {
        let err_code = match code.as_str() {
            "108" | "110" | "202" | "401" => "auth_failed",
            "207" | "411" | "412" => "rate_limited",
            "102" => "unsupported_language",
            _ => "http_error",
        };
        return Err(p_err(err_code, format!("youdao_err_{code}")));
    }
    let arr = doc.get("translation").and_then(Value::as_array)
        .ok_or_else(|| p_err("invalid_response", "youdao_missing_translation"))?;
    let out: Vec<String> = arr.iter().filter_map(Value::as_str).map(str::to_string).collect();
    if out.is_empty() {
        return Err(p_err("invalid_response", "youdao_empty_translation"));
    }
    let detected = doc.get("l").and_then(Value::as_str)
        .and_then(|l| l.split('2').next())
        .map(canonicalize_language_code)
        .unwrap_or_default();
    Ok((out, detected))
}

// ── 7. 腾讯云 TMT (TC3-HMAC-SHA256) ─────────────────────────────────────────

pub fn build_tencent_tmt_request(
    texts: &[String],
    source_lang: &str,
    target_lang: &str,
    profile: &TranslationProfile,
    unix_timestamp: i64,
    timeout_ms: i32,
) -> Result<ProviderHttpRequest, (String, String)> {
    let (secret_id, secret_key) = (profile.app_id.trim(), profile.api_key.trim());
    if secret_id.is_empty() || secret_key.is_empty() {
        return Err(p_err("missing_api_key", "Tencent TMT requires both SecretId and SecretKey"));
    }
    let region = if profile.region.trim().is_empty() { DEFAULT_TENCENT_TMT_REGION } else { profile.region.trim() };
    let base = if profile.base_url.trim().is_empty() { DEFAULT_TENCENT_TMT_BASE_URL } else { profile.base_url.trim() };
    let ep = parse_safe_endpoint_url(base, true).map_err(|e| p_err("invalid_endpoint", e))?;

    let src_code = if source_lang.trim().is_empty() || source_lang.eq_ignore_ascii_case("auto") {
        "auto".to_string()
    } else {
        to_tencent_tmt_lang_code(source_lang)
    };
    let dst_code = to_tencent_tmt_lang_code(target_lang);

    let is_batch = texts.len() > 1;
    let action = if is_batch {
        "TextTranslateBatch"
    } else {
        "TextTranslate"
    };
    let payload_json = if is_batch {
        json!({
            "SourceTextList": texts,
            "Source": src_code,
            "Target": dst_code,
            "ProjectId": 0
        })
    } else {
        json!({
            "SourceText": texts.first().map(String::as_str).unwrap_or(""),
            "Source": src_code,
            "Target": dst_code,
            "ProjectId": 0
        })
    };
    let payload = payload_json.to_string();
    let content_type = "application/json; charset=utf-8";
    let action_lower = action.to_ascii_lowercase();
    let date_iso = format_utc_date_iso(unix_timestamp);
    let ts_str = unix_timestamp.to_string();
    let hashed_payload = sha256_hex_lower(payload.as_bytes());

    let canonical_headers = format!(
        "content-type:{content_type}\nhost:{}\nx-tc-action:{action_lower}\n",
        ep.host_header_value
    );
    let signed_headers = "content-type;host;x-tc-action";
    let canonical_request = format!(
        "POST\n{}\n{}\n{canonical_headers}\n{signed_headers}\n{hashed_payload}",
        ep.canonical_path, ep.query
    );
    let hashed_canonical_req = sha256_hex_lower(canonical_request.as_bytes());
    let credential_scope = format!("{date_iso}/{TENCENT_TMT_SERVICE}/tc3_request");
    let string_to_sign =
        format!("TC3-HMAC-SHA256\n{ts_str}\n{credential_scope}\n{hashed_canonical_req}");

    let tc3_key = format!("TC3{secret_key}");
    let secret_date = hmac_sha256_bytes(tc3_key.as_bytes(), date_iso.as_bytes());
    let secret_service = hmac_sha256_bytes(&secret_date, TENCENT_TMT_SERVICE.as_bytes());
    let secret_signing = hmac_sha256_bytes(&secret_service, b"tc3_request");
    let signature = hmac_sha256_hex_lower(&secret_signing, string_to_sign.as_bytes());

    let authorization = format!(
        "TC3-HMAC-SHA256 Credential={secret_id}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}"
    );

    Ok(ProviderHttpRequest {
        method: "POST".to_string(),
        url: ep.normalized_url,
        headers: vec![
            ("Content-Type".to_string(), content_type.to_string()),
            ("X-TC-Action".to_string(), action.to_string()),
            ("X-TC-Version".to_string(), TENCENT_TMT_VERSION.to_string()),
            ("X-TC-Timestamp".to_string(), ts_str),
            ("X-TC-Region".to_string(), region.to_string()),
            ("Authorization".to_string(), authorization),
        ],
        body: payload,
        timeout_ms: timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
    })
}

pub fn parse_tencent_tmt_response(
    body: &str,
    expected_count: usize,
) -> Result<(Vec<String>, String), (String, String)> {
    let doc: Value = serde_json::from_str(body).map_err(|_| p_err("invalid_response", "tencent_tmt_invalid_json"))?;
    let resp = doc.get("Response").and_then(Value::as_object)
        .ok_or_else(|| p_err("invalid_response", "tencent_tmt_missing_response"))?;
    if let Some(err_obj) = resp.get("Error").and_then(Value::as_object) {
        let code = err_obj.get("Code").and_then(Value::as_str).unwrap_or("");
        let err_code = if code.starts_with("AuthFailure") || code.starts_with("UnauthorizedOperation") {
            "auth_failed"
        } else if code.starts_with("RequestLimitExceeded") {
            "rate_limited"
        } else if code.starts_with("UnsupportedOperation") {
            "unsupported_language"
        } else {
            "http_error"
        };
        return Err(p_err(err_code, if code.is_empty() { "tencent_tmt_api_error".into() } else { format!("tencent_tmt_{code}") }));
    }
    let detected = resp.get("Source").and_then(Value::as_str).map(canonicalize_language_code).unwrap_or_default();
    if let Some(arr) = resp.get("TargetTextList").and_then(Value::as_array) {
        if arr.len() != expected_count {
            return Err(p_err("invalid_response", "tencent_tmt_count_mismatch"));
        }
        let mut out = Vec::with_capacity(expected_count);
        for item in arr {
            let s = item.as_str().ok_or_else(|| p_err("invalid_response", "tencent_tmt_invalid_item"))?;
            out.push(s.to_string());
        }
        return Ok((out, detected));
    }
    if expected_count == 1
        && let Some(single) = resp.get("TargetText").and_then(Value::as_str)
    {
        return Ok((vec![single.to_string()], detected));
    }
    Err(p_err("invalid_response", "tencent_tmt_missing_target"))
}

// ── 8. 火山翻译 Volcengine (v4 HMAC-SHA256) ──────────────────────────────────

pub fn build_volc_translate_request(
    texts: &[String],
    source_lang: &str,
    target_lang: &str,
    profile: &TranslationProfile,
    unix_timestamp: i64,
    timeout_ms: i32,
) -> Result<ProviderHttpRequest, (String, String)> {
    let access_key = profile.app_id.trim();
    let secret_key = profile.api_key.trim();
    if access_key.is_empty() || secret_key.is_empty() {
        return Err((
            "missing_api_key".to_string(),
            "Volcengine Translate requires both AccessKey and SecretKey".to_string(),
        ));
    }
    let region = if profile.region.trim().is_empty() {
        DEFAULT_VOLC_TRANSLATE_REGION
    } else {
        profile.region.trim()
    };
    let raw_base = if profile.base_url.trim().is_empty() {
        DEFAULT_VOLC_TRANSLATE_BASE_URL
    } else {
        profile.base_url.trim()
    };
    let base_no_q = raw_base.split('?').next().unwrap_or(raw_base).trim_end_matches('/');
    let full_url = format!("{base_no_q}/?Action={VOLC_TRANSLATE_ACTION}&Version={VOLC_TRANSLATE_VERSION}");
    let ep = parse_safe_endpoint_url(&full_url, true)
        .map_err(|e| ("invalid_endpoint".to_string(), e))?;

    let mut body_json = json!({
        "TargetLanguage": to_volc_lang_code(target_lang),
        "TextList": texts,
    });
    if !source_lang.trim().is_empty() && !source_lang.eq_ignore_ascii_case("auto") {
        body_json["SourceLanguage"] = json!(to_volc_lang_code(source_lang));
    }
    let payload = body_json.to_string();
    let content_type = "application/json";
    let x_date = format_utc_basic_datetime(unix_timestamp);
    let short_date = format_utc_basic_date(unix_timestamp);
    let hashed_payload = sha256_hex_lower(payload.as_bytes());

    let canonical_query =
        format!("Action={VOLC_TRANSLATE_ACTION}&Version={VOLC_TRANSLATE_VERSION}");
    let canonical_headers = format!(
        "content-type:{content_type}\nhost:{}\nx-content-sha256:{hashed_payload}\nx-date:{x_date}\n",
        ep.host_header_value
    );
    let signed_headers = "content-type;host;x-content-sha256;x-date";
    let canonical_request = format!(
        "POST\n{}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{hashed_payload}",
        ep.canonical_path
    );
    let hashed_canonical_req = sha256_hex_lower(canonical_request.as_bytes());
    let credential_scope = format!("{short_date}/{region}/{VOLC_TRANSLATE_SERVICE}/request");
    let string_to_sign =
        format!("HMAC-SHA256\n{x_date}\n{credential_scope}\n{hashed_canonical_req}");

    let k_date = hmac_sha256_bytes(secret_key.as_bytes(), short_date.as_bytes());
    let k_region = hmac_sha256_bytes(&k_date, region.as_bytes());
    let k_service = hmac_sha256_bytes(&k_region, VOLC_TRANSLATE_SERVICE.as_bytes());
    let k_signing = hmac_sha256_bytes(&k_service, b"request");
    let signature = hmac_sha256_hex_lower(&k_signing, string_to_sign.as_bytes());

    let authorization = format!(
        "HMAC-SHA256 Credential={access_key}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}"
    );

    Ok(ProviderHttpRequest {
        method: "POST".to_string(),
        url: full_url,
        headers: vec![
            ("Content-Type".to_string(), content_type.to_string()),
            ("X-Date".to_string(), x_date),
            ("X-Content-Sha256".to_string(), hashed_payload),
            ("Authorization".to_string(), authorization),
        ],
        body: payload,
        timeout_ms: timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
    })
}

pub fn parse_volc_translate_response(
    body: &str,
    expected_count: usize,
) -> Result<(Vec<String>, String), (String, String)> {
    let doc: Value = serde_json::from_str(body).map_err(|_| p_err("invalid_response", "volc_invalid_json"))?;
    if let Some(err_obj) = doc.pointer("/ResponseMetadata/Error").and_then(Value::as_object) {
        let code = err_obj.get("Code").and_then(Value::as_str).unwrap_or("");
        let err_code = if code.contains("Signature") || code.contains("AccessKey")
            || code.contains("Auth") || code.contains("Unauthorized")
        {
            "auth_failed"
        } else if code.contains("Limit") || code.contains("Throttl") {
            "rate_limited"
        } else if code.contains("Language") {
            "unsupported_language"
        } else {
            "http_error"
        };
        return Err(p_err(err_code, if code.is_empty() { "volc_api_error".into() } else { format!("volc_{code}") }));
    }
    let arr = doc.get("TranslationList").and_then(Value::as_array)
        .ok_or_else(|| p_err("invalid_response", "volc_missing_translation_list"))?;
    if arr.len() != expected_count {
        return Err(p_err("invalid_response", "volc_count_mismatch"));
    }
    let mut out = Vec::with_capacity(expected_count);
    let mut detected = String::new();
    for item in arr {
        let txt = item.get("Translation").and_then(Value::as_str)
            .ok_or_else(|| p_err("invalid_response", "volc_invalid_item"))?;
        if detected.is_empty()
            && let Some(src) = item.get("DetectedSourceLanguage").and_then(Value::as_str)
        {
            detected = canonicalize_language_code(src);
        }
        out.push(txt.to_string());
    }
    Ok((out, detected))
}

// ── 9. 阿里云机器翻译 (纯 Rust SHA-1 / HMAC-SHA1 POP 签名) ──────────────────

/// 阿里云 POP 专用百分号编码（严格对 `+`/`*`/`~` 转义为 `%20`/`%2A`/`~`）。
pub fn pop_percent_encode(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len() * 2);
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0F) as usize] as char);
        }
    }
    out
}

/// 构造阿里云 `TranslateGeneral` POP/HMAC-SHA1 请求（零外部 `sha1` crate）。
pub fn build_ali_translate_request(
    text: &str,
    source_lang: &str,
    target_lang: &str,
    profile: &TranslationProfile,
    nonce: &str,
    unix_timestamp: i64,
    timeout_ms: i32,
) -> Result<ProviderHttpRequest, (String, String)> {
    let access_key_id = profile.app_id.trim();
    let access_key_secret = profile.api_key.trim();
    if access_key_id.is_empty() || access_key_secret.is_empty() {
        return Err((
            "missing_api_key".to_string(),
            "Aliyun Translate requires both AccessKeyId and AccessKeySecret".to_string(),
        ));
    }
    let base = if profile.base_url.trim().is_empty() {
        DEFAULT_ALI_TRANSLATE_BASE_URL
    } else {
        profile.base_url.trim()
    };
    let ep = parse_safe_endpoint_url(base, true)
        .map_err(|e| ("invalid_endpoint".to_string(), e))?;

    let src_code = if source_lang.trim().is_empty() || source_lang.eq_ignore_ascii_case("auto") {
        "auto".to_string()
    } else {
        to_ali_lang_code(source_lang)
    };
    let dst_code = to_ali_lang_code(target_lang);
    let ts_iso = format_utc_iso_datetime(unix_timestamp);

    let mut params = BTreeMap::new();
    params.insert("AccessKeyId", access_key_id.to_string());
    params.insert("Action", ALI_TRANSLATE_ACTION.to_string());
    params.insert("Format", "JSON".to_string());
    params.insert("FormatType", "text".to_string());
    params.insert("Scene", "general".to_string());
    params.insert("SignatureMethod", "HMAC-SHA1".to_string());
    params.insert("SignatureNonce", nonce.to_string());
    params.insert("SignatureVersion", "1.0".to_string());
    params.insert("SourceLanguage", src_code);
    params.insert("SourceText", text.to_string());
    params.insert("TargetLanguage", dst_code);
    params.insert("Timestamp", ts_iso);
    params.insert("Version", ALI_TRANSLATE_VERSION.to_string());

    let canonicalized_query: String = params
        .iter()
        .map(|(k, v)| format!("{}={}", pop_percent_encode(k), pop_percent_encode(v)))
        .collect::<Vec<_>>()
        .join("&");

    let string_to_sign = format!(
        "POST&{}&{}",
        pop_percent_encode("/"),
        pop_percent_encode(&canonicalized_query)
    );
    let signing_key = format!("{access_key_secret}&");
    let sig_bytes = hmac_sha1_bytes(signing_key.as_bytes(), string_to_sign.as_bytes());
    let signature = base64::engine::general_purpose::STANDARD.encode(sig_bytes);

    let form_body = format!(
        "{canonicalized_query}&Signature={}",
        pop_percent_encode(&signature)
    );

    Ok(ProviderHttpRequest {
        method: "POST".to_string(),
        url: ep.normalized_url,
        headers: vec![
            (
                "Content-Type".to_string(),
                "application/x-www-form-urlencoded; charset=utf-8".to_string(),
            ),
            ("Accept".to_string(), "application/json".to_string()),
        ],
        body: form_body,
        timeout_ms: timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
    })
}

pub fn parse_ali_translate_response(body: &str) -> Result<(String, String), (String, String)> {
    let doc: Value = serde_json::from_str(body)
        .map_err(|_| ("invalid_response".to_string(), "ali_invalid_json".to_string()))?;
    if let Some(code_str) = doc.get("Code").and_then(Value::as_str)
        && code_str != "200"
    {
        let err_code = if code_str.contains("AccessKey")
            || code_str.contains("Signature")
            || code_str.contains("Unauthorized")
            || code_str == "10004"
        {
            "auth_failed"
        } else if code_str.contains("Throttl") || code_str == "10003" {
            "rate_limited"
        } else if code_str.contains("Language") || code_str == "10008" {
            "unsupported_language"
        } else {
            "http_error"
        };
        return Err((err_code.to_string(), format!("ali_err_{code_str}")));
    }
    let Some(translated) = doc.pointer("/Data/Translated").and_then(Value::as_str) else {
        return Err((
            "invalid_response".to_string(),
            "ali_missing_translated".to_string(),
        ));
    };
    let detected = doc
        .pointer("/Data/DetectedLanguage")
        .and_then(Value::as_str)
        .map(canonicalize_language_code)
        .unwrap_or_default();
    Ok((translated.to_string(), detected))
}

// ── 10. Azure Translator ─────────────────────────────────────────────────────

pub fn build_azure_translator_request(
    texts: &[String],
    source_lang: &str,
    target_lang: &str,
    profile: &TranslationProfile,
    timeout_ms: i32,
) -> Result<ProviderHttpRequest, (String, String)> {
    let api_key = profile.api_key.trim();
    if api_key.is_empty() {
        return Err((
            "missing_api_key".to_string(),
            "Azure Translator subscription key is required".to_string(),
        ));
    }
    let base = if profile.base_url.trim().is_empty() {
        DEFAULT_AZURE_TRANSLATOR_BASE_URL
    } else {
        profile.base_url.trim()
    };
    let ep = parse_safe_endpoint_url(base, true)
        .map_err(|e| ("invalid_endpoint".to_string(), e))?;

    let mut url = ep.normalized_url.trim_end_matches('/').to_string();
    if ep.canonical_path == "/" || ep.canonical_path.is_empty() {
        url.push_str("/translate");
    }
    let sep = if url.contains('?') { '&' } else { '?' };
    if !url.contains("api-version=") {
        url.push(sep);
        url.push_str("api-version=");
        url.push_str(AZURE_API_VERSION);
    }
    url.push_str("&to=");
    url.push_str(&percent_encode_utf8(&to_azure_lang_code(target_lang)));
    if !source_lang.trim().is_empty() && !source_lang.eq_ignore_ascii_case("auto") {
        url.push_str("&from=");
        url.push_str(&percent_encode_utf8(&to_azure_lang_code(source_lang)));
    }

    let arr: Vec<Value> = texts.iter().map(|t| json!({ "Text": t })).collect();
    let mut headers = vec![
        (
            "Content-Type".to_string(),
            "application/json; charset=utf-8".to_string(),
        ),
        ("Ocp-Apim-Subscription-Key".to_string(), api_key.to_string()),
    ];
    let region = profile.region.trim();
    if !region.is_empty() {
        headers.push(("Ocp-Apim-Subscription-Region".to_string(), region.to_string()));
    }

    Ok(ProviderHttpRequest {
        method: "POST".to_string(),
        url,
        headers,
        body: Value::Array(arr).to_string(),
        timeout_ms: timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
    })
}

pub fn parse_azure_translator_response(
    body: &str,
    expected_count: usize,
) -> Result<(Vec<String>, String), (String, String)> {
    let doc: Value = serde_json::from_str(body).map_err(|_| p_err("invalid_response", "azure_invalid_json"))?;
    if let Some(err_obj) = doc.get("error").and_then(Value::as_object) {
        let code = err_obj.get("code").and_then(Value::as_i64).unwrap_or(0);
        let err_code = match code {
            401000 | 401001 | 403000 => "auth_failed",
            429000..=429002 => "rate_limited",
            400035 | 400036 => "unsupported_language",
            _ => "http_error",
        };
        return Err(p_err(err_code, format!("azure_err_{code}")));
    }
    let arr = doc.as_array().ok_or_else(|| p_err("invalid_response", "azure_invalid_root"))?;
    if arr.len() != expected_count {
        return Err(p_err("invalid_response", "azure_count_mismatch"));
    }
    let mut out = Vec::with_capacity(expected_count);
    let mut detected = String::new();
    for entry in arr {
        if detected.is_empty()
            && let Some(src) = entry.pointer("/detectedLanguage/language").and_then(Value::as_str)
        {
            detected = canonicalize_language_code(src);
        }
        let txt = entry.pointer("/translations/0/text").and_then(Value::as_str)
            .ok_or_else(|| p_err("invalid_response", "azure_missing_text"))?;
        out.push(txt.to_string());
    }
    Ok((out, detected))
}

// ── 11. 小牛翻译 NiuTrans ────────────────────────────────────────────────────

pub fn build_niutrans_request(
    text: &str,
    source_lang: &str,
    target_lang: &str,
    profile: &TranslationProfile,
    timeout_ms: i32,
) -> Result<ProviderHttpRequest, (String, String)> {
    let api_key = profile.api_key.trim();
    if api_key.is_empty() {
        return Err(p_err("missing_api_key", "NiuTrans API key is required"));
    }
    let base = if profile.base_url.trim().is_empty() { DEFAULT_NIUTRANS_BASE_URL } else { profile.base_url.trim() };
    let ep = parse_safe_endpoint_url(base, true).map_err(|e| p_err("invalid_endpoint", e))?;
    let from_code = if source_lang.trim().is_empty() || source_lang.eq_ignore_ascii_case("auto") {
        "auto".to_string()
    } else {
        to_niutrans_lang_code(source_lang)
    };
    let payload = json!({
        "from": from_code,
        "to": to_niutrans_lang_code(target_lang),
        "apikey": api_key,
        "src_text": text,
    });
    Ok(ProviderHttpRequest {
        method: "POST".into(),
        url: ep.normalized_url,
        headers: json_headers(),
        body: payload.to_string(),
        timeout_ms: timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
    })
}

pub fn parse_niutrans_response(body: &str) -> Result<(String, String), (String, String)> {
    let doc: Value = serde_json::from_str(body).map_err(|_| p_err("invalid_response", "niutrans_invalid_json"))?;
    if let Some(code_val) = doc.get("error_code").filter(|v| !v.is_null()) {
        let code = code_val.as_str().map(str::to_string).unwrap_or_else(|| code_val.to_string());
        if !code.is_empty() && code != "0" {
            let err_code = match code.as_str() {
                "13001" | "13002" | "13003" => "rate_limited",
                "13007" | "13008" | "14001" | "14002" => "auth_failed",
                _ => "http_error",
            };
            return Err(p_err(err_code, format!("niutrans_err_{code}")));
        }
    }
    let tgt = doc.get("tgt_text").and_then(Value::as_str)
        .ok_or_else(|| p_err("invalid_response", "niutrans_missing_tgt_text"))?;
    let detected = doc.get("from").and_then(Value::as_str).map(canonicalize_language_code).unwrap_or_default();
    Ok((tgt.to_string(), detected))
}

