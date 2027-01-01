//! P1 <-> P3 原位翻译跨进程桥接 (`overlay_translate_bridge.rs`)。
//!
//! 职责边界（对齐 SPEC §2.2.4 & §3）：
//! - 响应 P3 上行的 `overlay.translateBatch` (`kind: "rpc"`)；
//! - 立即 `thread::Builder::spawn` 后台线程执行真实 `translate_gateway::WinHttpSingleEngineExecutor`
//!   并回发 `HostEnvelope { kind: "rpc_resp", ... }`，绝不阻塞 P1 管道读线程；
//! - `endpointOverride` 严格仅放行 `t3k_translate::is_loopback_http_url` (`127.0.0.1` / `localhost`)
//!   测试桩并受 `airgap` 检查约束，生产路径 100% 走用户主翻译引擎。

use std::sync::{Arc, Mutex, OnceLock};
use std::thread;

use serde_json::{Value, json};
use t3k_config::ConfigStore;
use t3k_ipc::{HostEnvelope, OutboundPriority};
use t3k_translate::constants::PROVIDER_OPENAI_COMPATIBLE;
use t3k_translate::{
    TranslationProfile, TranslationSettings, is_keyless_public_openai_url, is_loopback_http_url,
    load_settings_from_store,
};

use super::compliance_guard::ComplianceGuard;
use super::http_client::{DEFAULT_HTTP_TIMEOUT_MS, HttpRequestOptions, http_request_with_options};
use super::managed_registry::ResidentRole;
use super::runtime_wiring::P1RuntimeCoordinator;
use super::translate_gateway::WinHttpSingleEngineExecutor;

/// 按宿主 `ConfigStore` 单例指针复用全局共享 `WinHttpSingleEngineExecutor`：
/// 保留 Edge 8 分钟 Token 缓存、300s 限流冷却与 120s LRU 译文缓存（隔离不同测试实例不串扰）。
fn shared_overlay_executor(
    config: &Arc<ConfigStore>,
    compliance: &Arc<ComplianceGuard>,
) -> Arc<WinHttpSingleEngineExecutor> {
    type SharedExecutorCache = Mutex<Option<(usize, Arc<WinHttpSingleEngineExecutor>)>>;
    static SHARED: OnceLock<SharedExecutorCache> = OnceLock::new();
    let cfg_key = Arc::as_ptr(config) as usize;
    let lock = SHARED.get_or_init(|| Mutex::new(None));
    let mut guard = lock.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((cached_key, ref exec)) = *guard
        && cached_key == cfg_key
    {
        return Arc::clone(exec);
    }
    let fresh = Arc::new(WinHttpSingleEngineExecutor::new(
        Arc::clone(config),
        Some(Arc::clone(compliance)),
    ));
    *guard = Some((cfg_key, Arc::clone(&fresh)));
    fresh
}

/// 若该下行/上行信封属于 `overlay.translateBatch`，立即在后台线程异步执行并返回 `true`。
pub(crate) fn try_handle_inbound(coord: &Arc<P1RuntimeCoordinator>, env: &HostEnvelope) -> bool {
    let target = env.target.as_str();
    let method = env.method.as_str();
    if method == "overlay.translateBatch"
        || (matches!(target, "host" | "overlay" | "translate") && method == "translateBatch")
    {
        handle_overlay_translate_batch(coord, env);
        return true;
    }
    false
}

/// 在后台线程异步执行 `overlay.translateBatch` 并向 `OverlayHost` 回发 `rpc_resp`。
pub(crate) fn handle_overlay_translate_batch(
    coord: &Arc<P1RuntimeCoordinator>,
    env: &HostEnvelope,
) {
    let reg = Arc::clone(coord.registry());
    let config = Arc::clone(coord.config_store());
    let compliance = Arc::clone(coord.compliance());
    let payload = env.payload.clone();
    let rpc_id = env.id;
    let target = env.target.clone();
    let method = env.method.clone();
    let trace_id = env.trace_id.clone();

    let _ = thread::Builder::new()
        .name(format!("t3k-ov-tr-{rpc_id}"))
        .spawn(move || {
            let resp_payload = execute_overlay_translate_batch(&config, &compliance, &payload);
            if rpc_id != 0 {
                let resp = HostEnvelope {
                    kind: "rpc_resp".to_string(),
                    id: rpc_id,
                    target,
                    method,
                    payload: resp_payload,
                    trace_id,
                };
                let _ = reg.send_resident_envelope(
                    ResidentRole::OverlayHost,
                    &resp,
                    OutboundPriority::ControlHigh,
                );
            }
        });
}

/// 执行 `overlay.translateBatch` 批量文本翻译（支持生产引擎与受控 loopback 测试桩）。
pub fn execute_overlay_translate_batch(
    config: &Arc<ConfigStore>,
    compliance: &Arc<ComplianceGuard>,
    payload: &Value,
) -> Value {
    let texts: Vec<String> = payload
        .get("texts")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|v| v.as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default();

    if texts.is_empty() {
        return json!({
            "ok": true,
            "translations": [],
            "detectedSourceLangs": [],
            "error": Value::Null,
        });
    }

    let source_lang = payload
        .get("sourceLang")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("auto");
    let target_lang = payload
        .get("targetLang")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("zh-CN");
    let bypass_cache = payload
        .get("bypassCache")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let endpoint_override = payload
        .get("endpointOverride")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if let Some(ep) = endpoint_override {
        if !is_loopback_http_url(ep) {
            return json!({
                "ok": false,
                "translations": [],
                "detectedSourceLangs": [],
                "error": "endpointOverride must be a loopback HTTP URL (127.0.0.1 / localhost)",
            });
        }
        let airgap = compliance.is_airgap_mode_enabled(config);
        let allow_loopback = config.get_or("/network/allowLoopbackInAirgap", false)
            || config.get_or("/translate/allowLocalInAirgap", false);
        if airgap && !allow_loopback {
            compliance.record_audit("overlay.translateBatch", ep, "E_AIRGAP_BLOCKED", "L0");
            return json!({
                "ok": false,
                "translations": [],
                "detectedSourceLangs": [],
                "error": "E_AIRGAP_BLOCKED: loopback endpointOverride blocked by airgap mode",
            });
        }
        return execute_loopback_override(
            config,
            compliance,
            ep,
            &texts,
            source_lang,
            target_lang,
            bypass_cache,
        );
    }

    let settings = load_settings_from_store(config);
    let requested_engine = payload
        .get("engineId")
        .or_else(|| payload.get("engine"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let engine_id = resolve_requested_or_primary_engine_id(&settings, requested_engine);
    let exec = shared_overlay_executor(config, compliance);
    translate_texts_with_executor(
        &exec,
        &engine_id,
        &texts,
        source_lang,
        target_lang,
        &settings,
        bypass_cache,
    )
}

fn resolve_requested_or_primary_engine_id(
    settings: &TranslationSettings,
    requested: Option<&str>,
) -> String {
    if let Some(raw) = requested {
        let low = raw.to_ascii_lowercase();
        if let Some(prof) = settings
            .profiles
            .iter()
            .find(|p| p.id.eq_ignore_ascii_case(raw) || p.kind.eq_ignore_ascii_case(raw))
        {
            return prof.id.clone();
        }
        return match low.as_str() {
            "free_auto" | "auto_free" => "auto_free".to_string(),
            "edge" | "edge_free" => "edge_free".to_string(),
            "google" | "google_free" => "google_free".to_string(),
            "index" | "index_translate" => "index_translate".to_string(),
            _ => raw.to_string(),
        };
    }
    resolve_primary_engine_id(settings)
}

fn execute_loopback_override(
    config: &Arc<ConfigStore>,
    compliance: &Arc<ComplianceGuard>,
    ep: &str,
    texts: &[String],
    source_lang: &str,
    target_lang: &str,
    bypass_cache: bool,
) -> Value {
    let low = ep.to_ascii_lowercase();
    if low.contains("/translate_a/single") {
        let settings = load_settings_from_store(config);
        let exec =
            WinHttpSingleEngineExecutor::new(Arc::clone(config), Some(Arc::clone(compliance)));
        exec.set_google_free_url_override(Some(ep.to_string()));
        return translate_texts_with_executor(
            &exec,
            "google_free",
            texts,
            source_lang,
            target_lang,
            &settings,
            bypass_cache,
        );
    }

    if low.ends_with("/v1") || low.ends_with("/chat/completions") {
        let mut settings = load_settings_from_store(config);
        let mut prof = TranslationProfile::default();
        prof.id = "overlay_loopback_test".to_string();
        prof.kind = PROVIDER_OPENAI_COMPATIBLE.to_string();
        prof.display_name = "Loopback Mock".to_string();
        prof.base_url = ep.to_string();
        prof.model = "mock-translate".to_string();
        prof.api_key = "loopback-mock-key".to_string();
        prof.enabled = true;
        settings.profiles.push(prof);
        let exec =
            WinHttpSingleEngineExecutor::new(Arc::clone(config), Some(Arc::clone(compliance)));
        return translate_texts_with_executor(
            &exec,
            "overlay_loopback_test",
            texts,
            source_lang,
            target_lang,
            &settings,
            bypass_cache,
        );
    }

    let body = json!({
        "texts": texts,
        "sourceLang": source_lang,
        "targetLang": target_lang,
    })
    .to_string()
    .into_bytes();
    let opts = HttpRequestOptions {
        timeout_ms: DEFAULT_HTTP_TIMEOUT_MS,
        ..Default::default()
    };
    let resp = match http_request_with_options(
        "POST",
        ep,
        &[("Content-Type", "application/json; charset=utf-8")],
        Some(&body),
        &opts,
    ) {
        Ok(r) => r,
        Err(err) => {
            return json!({
                "ok": false,
                "translations": [],
                "detectedSourceLangs": [],
                "error": format!("loopback translate HTTP failed: {err}"),
            });
        }
    };
    if !(200..300).contains(&resp.status_code) {
        return json!({
            "ok": false,
            "translations": [],
            "detectedSourceLangs": [],
            "error": format!("loopback translate HTTP status {}", resp.status_code),
        });
    }
    let Ok(parsed) = serde_json::from_slice::<Value>(&resp.body) else {
        return json!({
            "ok": false,
            "translations": [],
            "detectedSourceLangs": [],
            "error": "loopback translate returned invalid JSON",
        });
    };
    let translations: Vec<String> = parsed
        .get("translations")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|v| v.as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default();
    if translations.len() != texts.len() {
        return json!({
            "ok": false,
            "translations": [],
            "detectedSourceLangs": [],
            "error": format!(
                "loopback translate count mismatch: expected {}, got {}",
                texts.len(),
                translations.len()
            ),
        });
    }
    let detected: Vec<String> = parsed
        .get("detectedSourceLangs")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|v| v.as_str().unwrap_or(source_lang).to_string())
                .collect()
        })
        .unwrap_or_else(|| vec![source_lang.to_string(); texts.len()]);
    json!({
        "ok": true,
        "translations": translations,
        "detectedSourceLangs": detected,
        "error": Value::Null,
    })
}

fn resolve_primary_engine_id(settings: &TranslationSettings) -> String {
    let active = settings.active_profile_id.trim();
    if !active.is_empty()
        && settings
            .profiles
            .iter()
            .any(|p| p.id == active && p.enabled)
    {
        return active.to_string();
    }
    let prov = settings.provider.trim();
    if !prov.is_empty() && prov != "auto_free" && !prov.eq_ignore_ascii_case("free_auto") {
        if prov == "openai_compatible" && settings.openai_api_key.trim().is_empty() {
            // 保留免 Key 公开兼容端点（如 Index-Translate）与本机回环端点（如 Ollama），绝不误回退 free_primary
            let base = settings.openai_base_url.trim();
            let keyless_endpoint = !base.is_empty()
                && (is_keyless_public_openai_url(base) || is_loopback_http_url(base));
            let has_enabled_keyless_profile = settings.profiles.iter().any(|p| {
                p.enabled
                    && p.kind.eq_ignore_ascii_case("openai_compatible")
                    && (is_keyless_public_openai_url(p.base_url.trim())
                        || is_loopback_http_url(p.base_url.trim())
                        || !p.api_key.trim().is_empty())
            });
            if !keyless_endpoint && !has_enabled_keyless_profile {
                return free_primary_engine_id(&settings.free_primary);
            }
        }
        return prov.to_string();
    }
    free_primary_engine_id(&settings.free_primary)
}

fn free_primary_engine_id(free_primary: &str) -> String {
    match free_primary.trim().to_ascii_lowercase().as_str() {
        "google" | "google_free" => "google_free".to_string(),
        "index" | "index_translate" => "index_translate".to_string(),
        _ => "edge_free".to_string(),
    }
}

fn translate_batch_recursive(
    exec: &WinHttpSingleEngineExecutor,
    engine_id: &str,
    texts: &[String],
    source_lang: &str,
    target_lang: &str,
    settings: &TranslationSettings,
    bypass_cache: bool,
) -> Result<(Vec<String>, Vec<String>), String> {
    if texts.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    if texts.len() == 1 {
        let item = &texts[0];
        if item.trim().is_empty() {
            return Ok((vec![item.clone()], vec![source_lang.to_string()]));
        }
        let res = exec.translate_single_with_options(
            engine_id,
            item,
            source_lang,
            target_lang,
            settings,
            bypass_cache,
        );
        if !res.success {
            return Err(format!("{}: {}", res.error_code, res.error_detail));
        }
        let det = if res.detected_source_lang.is_empty() {
            source_lang.to_string()
        } else {
            res.detected_source_lang
        };
        return Ok((vec![res.translated_text], vec![det]));
    }

    // 批量无内置换行且总字符不过大时优先合并一次发送；若失败或行数错配则递归二分拆分
    const MAX_BATCH_JOIN_CHARS: usize = 3_600;
    let total_chars: usize = texts.iter().map(|s| s.chars().count()).sum();
    if total_chars <= MAX_BATCH_JOIN_CHARS && texts.iter().all(|t| !t.contains('\n')) {
        let joined = texts.join("\n");
        let batch_res = exec.translate_single_with_options(
            engine_id,
            &joined,
            source_lang,
            target_lang,
            settings,
            bypass_cache,
        );
        if batch_res.success {
            let split: Vec<String> = batch_res
                .translated_text
                .lines()
                .map(|s| s.to_string())
                .collect();
            if split.len() == texts.len() {
                let det = if batch_res.detected_source_lang.is_empty() {
                    source_lang.to_string()
                } else {
                    batch_res.detected_source_lang
                };
                return Ok((split, vec![det; texts.len()]));
            }
        } else if batch_res.error_code == "airgap_blocked"
            || batch_res.error_code == "auth_failed"
            || batch_res.error_code == "missing_api_key"
        {
            return Err(format!("{}: {}", batch_res.error_code, batch_res.error_detail));
        }
    }

    let mid = texts.len() / 2;
    let (mut left_tr, mut left_det) = translate_batch_recursive(
        exec,
        engine_id,
        &texts[..mid],
        source_lang,
        target_lang,
        settings,
        bypass_cache,
    )?;
    let (right_tr, right_det) = translate_batch_recursive(
        exec,
        engine_id,
        &texts[mid..],
        source_lang,
        target_lang,
        settings,
        bypass_cache,
    )?;
    left_tr.extend(right_tr);
    left_det.extend(right_det);
    Ok((left_tr, left_det))
}

fn translate_texts_with_executor(
    exec: &WinHttpSingleEngineExecutor,
    engine_id: &str,
    texts: &[String],
    source_lang: &str,
    target_lang: &str,
    settings: &TranslationSettings,
    bypass_cache: bool,
) -> Value {
    match translate_batch_recursive(
        exec,
        engine_id,
        texts,
        source_lang,
        target_lang,
        settings,
        bypass_cache,
    ) {
        Ok((translations, detected)) => json!({
            "ok": true,
            "translations": translations,
            "detectedSourceLangs": detected,
            "error": Value::Null,
        }),
        Err(err) => json!({
            "ok": false,
            "translations": [],
            "detectedSourceLangs": [],
            "error": err,
        }),
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use super::*;

    fn spawn_once_mock_server<F>(max_req: usize, mut handler: F) -> std::net::SocketAddr
    where
        F: FnMut(&str) -> String + Send + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut served = 0usize;
            while served < max_req && !stop_bg.load(Ordering::Relaxed) && Instant::now() < deadline {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut buf = Vec::with_capacity(4096);
                        let mut tmp = [0u8; 2048];
                        let mut expected_total: Option<usize> = None;
                        loop {
                            match stream.read(&mut tmp) {
                                Ok(0) | Err(_) => break,
                                Ok(n) => {
                                    buf.extend_from_slice(&tmp[..n]);
                                    if expected_total.is_none()
                                        && let Some(hdr_end) = buf.windows(4).position(|w| w == b"\r\n\r\n")
                                    {
                                        let hdr_str = String::from_utf8_lossy(&buf[..hdr_end]);
                                        let cl = hdr_str
                                            .lines()
                                            .find_map(|line| {
                                                let (k, v) = line.split_once(':')?;
                                                k.trim()
                                                    .eq_ignore_ascii_case("content-length")
                                                    .then(|| v.trim().parse::<usize>().ok())
                                                    .flatten()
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
                            }
                        }
                        let req = String::from_utf8_lossy(&buf).into_owned();
                        let body = handler(&req);
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.flush();
                        served += 1;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        addr
    }

    #[test]
    fn rejects_non_loopback_override_and_respects_airgap_for_loopback_stub() {
        let cfg = Arc::new(ConfigStore::new());
        let compliance = Arc::new(ComplianceGuard::open(None, true));

        // 1. 严禁非 loopback endpointOverride（含 userinfo 与后缀绕过）
        for evil_url in [
            "https://evil.example.com/steal",
            "http://[::1].evil.example.com/steal",
            "http://127.0.0.1:80@evil.example.com/steal",
            "http://localhost:pass@evil.example.com/steal",
        ] {
            let rejected = execute_overlay_translate_batch(
                &cfg,
                &compliance,
                &json!({
                    "texts": ["Hello"],
                    "targetLang": "zh-CN",
                    "endpointOverride": evil_url
                }),
            );
            assert_eq!(rejected["ok"], json!(false), "should reject {evil_url}");
            assert!(
                rejected["error"].as_str().unwrap().contains("loopback"),
                "unexpected error for {evil_url}: {}",
                rejected["error"]
            );
        }

        // 2. airgap 开启且未放行 loopback 时必须拦截
        cfg.set_value("/network/airgapMode", json!(true)).unwrap();
        let blocked = execute_overlay_translate_batch(
            &cfg,
            &compliance,
            &json!({
                "texts": ["Hello"],
                "targetLang": "zh-CN",
                "endpointOverride": "http://127.0.0.1:59999/batch"
            }),
        );
        assert_eq!(blocked["ok"], json!(false));
        assert!(blocked["error"].as_str().unwrap().contains("E_AIRGAP_BLOCKED"));

        // 3. 开启 allowLoopbackInAirgap 后回环测试桩可成功往返翻译
        cfg.set_value("/network/allowLoopbackInAirgap", json!(true))
            .unwrap();
        let addr = spawn_once_mock_server(1, |req| {
            assert!(req.contains("Hello world"));
            json!({
                "translations": ["你好世界", "第二行"],
                "detectedSourceLangs": ["en", "en"]
            })
            .to_string()
        });
        let ok_res = execute_overlay_translate_batch(
            &cfg,
            &compliance,
            &json!({
                "texts": ["Hello world", "Second line"],
                "sourceLang": "auto",
                "targetLang": "zh-CN",
                "endpointOverride": format!("http://{addr}/batch")
            }),
        );
        assert_eq!(ok_res["ok"], json!(true));
        assert_eq!(ok_res["translations"], json!(["你好世界", "第二行"]));
    }

    #[test]
    fn requested_engine_id_overrides_primary_settings_cleanly() {
        let mut settings = TranslationSettings::default();
        settings.provider = "edge_free".to_string();
        let mut prof = TranslationProfile::default();
        prof.id = "deepl_work".to_string();
        prof.kind = "deepl".to_string();
        prof.display_name = "DeepL Work".to_string();
        prof.enabled = true;
        settings.profiles.push(prof);
        assert_eq!(resolve_requested_or_primary_engine_id(&settings, None), "edge_free");
        assert_eq!(
            resolve_requested_or_primary_engine_id(&settings, Some("google_free")),
            "google_free"
        );
        assert_eq!(
            resolve_requested_or_primary_engine_id(&settings, Some("deepl")),
            "deepl_work"
        );
        settings.provider = "free_auto".to_string();
        settings.free_primary = "google".to_string();
        assert_eq!(
            resolve_requested_or_primary_engine_id(&settings, None),
            "google_free"
        );
        assert_eq!(
            resolve_requested_or_primary_engine_id(&settings, Some("free_auto")),
            "auto_free"
        );
    }

    #[test]
    fn overlay_translate_batch_respects_bypass_cache_flag() {
        let cfg = Arc::new(ConfigStore::new());
        let compliance = Arc::new(ComplianceGuard::open(None, true));
        let req_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let req_count_srv = Arc::clone(&req_count);

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let handle = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !stop_bg.load(Ordering::Relaxed) && Instant::now() < deadline {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut buf = [0u8; 4096];
                        let _ = stream.read(&mut buf);
                        let n = req_count_srv.fetch_add(1, Ordering::SeqCst) + 1;
                        let body = json!({
                            "choices": [{ "message": { "content": format!("译文#{n}") } }]
                        })
                        .to_string();
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.flush();
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        cfg.set_value(
            "/translate/profiles",
            json!([{
                "id": "ov_bypass_test",
                "kind": "openai_compatible",
                "displayName": "Loopback Bypass",
                "baseUrl": format!("http://{addr}/v1"),
                "model": "mock-gpt",
                "apiKey": "sk-good",
                "enabled": true,
                "priority": 1
            }]),
        )
        .unwrap();
        cfg.set_value("/translate/activeProfileId", json!("ov_bypass_test"))
            .unwrap();

        let r1 = execute_overlay_translate_batch(
            &cfg,
            &compliance,
            &json!({
                "texts": ["Hello"],
                "sourceLang": "en",
                "targetLang": "zh-CN",
                "bypassCache": false
            }),
        );
        assert_eq!(r1["ok"], json!(true));
        assert_eq!(r1["translations"], json!(["译文#1"]));
        assert_eq!(req_count.load(Ordering::SeqCst), 1);

        // bypassCache = false 命中缓存
        let r2 = execute_overlay_translate_batch(
            &cfg,
            &compliance,
            &json!({
                "texts": ["Hello"],
                "sourceLang": "en",
                "targetLang": "zh-CN",
                "bypassCache": false
            }),
        );
        assert_eq!(r2["translations"], json!(["译文#1"]));
        assert_eq!(req_count.load(Ordering::SeqCst), 1);

        // bypassCache = true 必须穿透缓存重新发起真实请求
        let r3 = execute_overlay_translate_batch(
            &cfg,
            &compliance,
            &json!({
                "texts": ["Hello"],
                "sourceLang": "en",
                "targetLang": "zh-CN",
                "bypassCache": true
            }),
        );
        assert_eq!(r3["ok"], json!(true));
        assert_eq!(r3["translations"], json!(["译文#2"]));
        assert_eq!(req_count.load(Ordering::SeqCst), 2);

        stop.store(true, Ordering::Relaxed);
        let _ = handle.join();
    }
}
