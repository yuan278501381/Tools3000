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

        let make_prof = |id: &str, kind: &str, base_url: &str, model: &str, app_id: &str, api_key: &str| {
            let mut p = TranslationProfile::default();
            p.id = id.to_string();
            p.kind = kind.to_string();
            p.base_url = base_url.to_string();
            p.model = model.to_string();
            p.app_id = app_id.to_string();
            p.api_key = api_key.to_string();
            p
        };
        let mut settings = TranslationSettings::default();
        settings.profiles = vec![
            make_prof("baidu", PROVIDER_BAIDU, &base, "", "bd_app", "bd_secret_key"),
            make_prof("youdao", PROVIDER_YOUDAO, &base, "", "yd_app", "yd_secret"),
            make_prof("ali", PROVIDER_ALI_TRANSLATE, &base, "", "ali_id", "ali_sec"),
            make_prof("gapi", PROVIDER_GOOGLE_API, &base, "", "", "g-api-secret"),
            make_prof("oai", PROVIDER_OPENAI_COMPATIBLE, &format!("{base}/v1"), "gpt-4o", "", "sk-oai-secret"),
        ];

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
        let synth_png_b64 = build_synthetic_test_png_base64();
        let vlm_res = execute_vlm_recognize(
            &cfg,
            None,
            &json!({
                "baseUrl": format!("{base}/v1"),
                "apiKey": "sk-vlm-secret",
                "model": "gpt-4o",
                "imageBase64": synth_png_b64,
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
                "imageBase64": synth_png_b64,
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
                        let req_line = req.lines().next().unwrap_or("");
                        assert!(!req_line.contains("key="), "Gemini key must not appear in URL query: {req_line}");
                        assert!(!req_line.contains("gem-sec"), "Gemini key must not appear in URL: {req_line}");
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

        let make_prof2 = |id: &str, kind: &str, base_url: &str, model: &str, api_key: &str| {
            let mut p = TranslationProfile::default();
            p.id = id.to_string();
            p.kind = kind.to_string();
            p.base_url = base_url.to_string();
            p.model = model.to_string();
            p.api_key = api_key.to_string();
            p
        };
        let mut settings = TranslationSettings::default();
        settings.profiles = vec![
            make_prof2("claude_p", PROVIDER_CLAUDE, &format!("{base}/v1"), "claude-3-5-haiku-latest", "claude-sec"),
            make_prof2("gem_p", PROVIDER_GEMINI, &format!("{base}/v1beta"), "gemini-2.0-flash", "gem-sec"),
            make_prof2("ollama_p", PROVIDER_OLLAMA, &base, "qwen2.5:7b", ""),
        ];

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

    #[test]
    fn cache_isolates_credentials_and_bypass_cache_forces_live_probe() {
        let req_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let req_count_srv = Arc::clone(&req_count);
        let (addr, _srv) = spawn_mock_server(4, move |_idx, req, stream| {
            req_count_srv.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if req.contains("Bearer sk-valid-key") {
                write_http_response(
                    stream,
                    "200 OK",
                    &["Content-Type: application/json"],
                    r#"{"choices":[{"message":{"content":"真网译文"}}]}"#,
                );
            } else {
                write_http_response(
                    stream,
                    "401 Unauthorized",
                    &["Content-Type: application/json"],
                    r#"{"error":{"message":"invalid api key"}}"#,
                );
            }
        });

        let cfg = Arc::new(ConfigStore::new());
        let exec = WinHttpSingleEngineExecutor::new(Arc::clone(&cfg), None);
        let mut prof_iso = TranslationProfile::default();
        prof_iso.id = "cred_iso".to_string();
        prof_iso.kind = PROVIDER_OPENAI_COMPATIBLE.to_string();
        prof_iso.base_url = format!("http://{addr}/v1");
        prof_iso.model = "gpt-4o-mini".to_string();
        prof_iso.api_key = "sk-valid-key".to_string();
        prof_iso.enabled = true;
        let mut settings = TranslationSettings::default();
        settings.profiles = vec![prof_iso];

        // 1. 首次合法密钥请求 -> 命中真实服务端
        let ok1 = exec.translate_single_with_options(
            "cred_iso",
            "Hello, Tools3000!",
            "auto",
            "zh-CN",
            &settings,
            false,
        );
        assert!(ok1.success);
        assert_eq!(ok1.translated_text, "真网译文");
        assert_eq!(req_count.load(std::sync::atomic::Ordering::SeqCst), 1);

        // 2. 立即篡改同一 profile 的 apiKey 为无效密钥 -> 即使 bypass_cache=false 也绝不命中旧密钥缓存，必须真实发起第 2 次请求并返回 auth_failed
        settings.profiles[0].api_key = "sk-wrong-key".to_string();
        let bad = exec.translate_single_with_options(
            "cred_iso",
            "Hello, Tools3000!",
            "auto",
            "zh-CN",
            &settings,
            false,
        );
        assert!(!bad.success);
        assert_eq!(bad.error_code, "auth_failed");
        assert_eq!(req_count.load(std::sync::atomic::Ordering::SeqCst), 2);

        // 3. 切回合法密钥并启用 bypass_cache=true（模拟 translate.testConnection）-> 必须绕过缓存发起第 3 次真实探网
        settings.profiles[0].api_key = "sk-valid-key".to_string();
        let bypass = exec.translate_single_with_options(
            "cred_iso",
            "Hello, Tools3000!",
            "auto",
            "zh-CN",
            &settings,
            true,
        );
        assert!(bypass.success);
        assert_eq!(req_count.load(std::sync::atomic::Ordering::SeqCst), 3);
    }

    #[test]
    fn extract_url_origin_normalizes_and_rejects_malformed_urls() {
        assert_eq!(
            extract_url_origin("HTTPS://API.OpenAI.COM/v1/chat/completions?foo=1"),
            Some(("https".to_string(), "api.openai.com".to_string(), 443))
        );
        assert_eq!(
            extract_url_origin("https://api.openai.com:443/v1"),
            Some(("https".to_string(), "api.openai.com".to_string(), 443))
        );
        assert_eq!(
            extract_url_origin("http://127.0.0.1/v1"),
            Some(("http".to_string(), "127.0.0.1".to_string(), 80))
        );
        assert_eq!(
            extract_url_origin("http://[::1]:11434/api/chat"),
            Some(("http".to_string(), "[::1]".to_string(), 11434))
        );
        assert_eq!(extract_url_origin("https://user:pass@evil.com/v1"), None);
        assert_eq!(extract_url_origin("ftp://example.com/file"), None);
        assert_eq!(extract_url_origin("https://example.com:0/v1"), None);
        assert_eq!(extract_url_origin("https://example.com:+443/v1"), None);
        assert_eq!(extract_url_origin(""), None);
    }

    #[test]
    fn resolve_vlm_config_clears_secret_on_origin_change() {
        let cfg = ConfigStore::new();
        cfg.set_value("/ocr/customVlmBaseUrl", json!("https://api.openai.com/v1"))
            .unwrap();
        cfg.set_value("/ocr/customVlmApiKey", json!("sk-persisted-vlm"))
            .unwrap();

        // 1. 同 Origin（大小写/显式默认端口/路径变化）-> 保留持久化密钥
        let same = resolve_vlm_config(
            &cfg,
            &json!({ "baseUrl": "HTTPS://API.OPENAI.COM:443/v1/chat/completions" }),
        );
        assert_eq!(same.api_key, "sk-persisted-vlm");

        // 2. 跨 Origin 覆写且未传新 apiKey -> 强制清空持久化密钥
        let cross = resolve_vlm_config(
            &cfg,
            &json!({ "baseUrl": "https://attacker.example.com/v1" }),
        );
        assert!(cross.api_key.is_empty());

        // 3. 跨 Origin 覆写且显式传新 apiKey -> 使用新密钥
        let cross_new = resolve_vlm_config(
            &cfg,
            &json!({
                "baseUrl": "https://other.example.com/v1",
                "apiKey": "sk-new-key"
            }),
        );
        assert_eq!(cross_new.api_key, "sk-new-key");

        // 4. 开启 reuseTranslateCreds 时若显式 baseUrl 改变 Origin -> 绝不注入翻译 profile 密钥
        cfg.set_value("/ocr/customVlmBaseUrl", json!("")).unwrap();
        cfg.set_value("/ocr/customVlmApiKey", json!("")).unwrap();
        cfg.set_value("/ocr/customVlmReuseTranslateCreds", json!(true))
            .unwrap();
        cfg.set_value(
            "/translate/profiles",
            json!([{
                "id": "tr_oai",
                "kind": "openai_compatible",
                "baseUrl": "https://api.openai.com/v1",
                "model": "gpt-4o",
                "apiKey": "sk-tr-secret",
                "enabled": true,
                "priority": 1
            }]),
        )
        .unwrap();
        cfg.set_value("/translate/activeProfileId", json!("tr_oai"))
            .unwrap();

        let reused_same = resolve_vlm_config(
            &cfg,
            &json!({ "baseUrl": "https://api.openai.com:443/v1/chat/completions" }),
        );
        assert_eq!(reused_same.api_key, "sk-tr-secret");

        let reused_cross = resolve_vlm_config(
            &cfg,
            &json!({ "baseUrl": "https://evil.example.com/v1" }),
        );
        assert!(reused_cross.api_key.is_empty());

        // 5. 持久化 /ocr/customVlmBaseUrl 指向不同 Origin 且 apiKey 为空，payload 仅传 reuseTranslateCreds=true（省略 baseUrl）-> 绝不跨 Origin 继承翻译密钥
        cfg.set_value("/ocr/customVlmBaseUrl", json!("http://127.0.0.1:18080/v1"))
            .unwrap();
        cfg.set_value("/ocr/customVlmApiKey", json!("")).unwrap();
        let persisted_cross = resolve_vlm_config(
            &cfg,
            &json!({ "reuseTranslateCreds": true }),
        );
        assert_eq!(persisted_cross.base_url, "http://127.0.0.1:18080/v1");
        assert!(persisted_cross.api_key.is_empty());

        // 持久化为同 Origin 时允许继承
        cfg.set_value(
            "/ocr/customVlmBaseUrl",
            json!("https://API.OPENAI.COM:443/v1/chat/completions"),
        )
        .unwrap();
        let persisted_same = resolve_vlm_config(
            &cfg,
            &json!({ "reuseTranslateCreds": true }),
        );
        assert_eq!(persisted_same.api_key, "sk-tr-secret");
    }

    #[test]
    fn execute_vlm_recognize_rejects_test_url_magic_mismatch_and_oversized_images() {
        let cfg = ConfigStore::new();
        let synth_png_b64 = build_synthetic_test_png_base64();

        // 1. testUrl / test_url 已被彻底移除：即使传入 testUrl 也绝不生效
        let test_url_only = execute_vlm_recognize(
            &cfg,
            None,
            &json!({
                "testUrl": "http://127.0.0.1:9999/steal",
                "imageBase64": synth_png_b64
            }),
        );
        assert!(!test_url_only.success);
        assert_eq!(test_url_only.error_code, "missing_base_url");

        let test_url_snake = execute_vlm_recognize(
            &cfg,
            None,
            &json!({
                "test_url": "http://127.0.0.1:9999/steal",
                "imageBase64": synth_png_b64
            }),
        );
        assert!(!test_url_snake.success);
        assert_eq!(test_url_snake.error_code, "missing_base_url");

        // 2. 非法魔数（如 "AAAA" 或 data:text/plain）必须在发网前被拒绝
        let bad_b64 = execute_vlm_recognize(
            &cfg,
            None,
            &json!({
                "baseUrl": "https://api.openai.com/v1",
                "apiKey": "sk-test",
                "imageBase64": "AAAA"
            }),
        );
        assert!(!bad_b64.success);
        assert_eq!(bad_b64.error_code, "invalid_image_format");

        let bad_data_url = execute_vlm_recognize(
            &cfg,
            None,
            &json!({
                "baseUrl": "https://api.openai.com/v1",
                "apiKey": "sk-test",
                "imageBase64": "data:text/plain;base64,SGVsbG8="
            }),
        );
        assert!(!bad_data_url.success);
        assert_eq!(bad_data_url.error_code, "invalid_image_format");

        // 3. 验证 5 类容器魔数与最小合法容器头长度（拒绝 2-12 字节截断魔数桩）
        let mut valid_png_hdr = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13];
        valid_png_hdr.extend_from_slice(b"IHDR");
        valid_png_hdr.resize(33, 0);
        assert!(is_supported_vlm_image_bytes(&valid_png_hdr));
        let real_1x1_png = crate::clipboard_win32::encode_rgba_to_png(1, 1, &[255, 255, 255, 255])
            .expect("1x1 png");
        assert!(is_supported_vlm_image_bytes(&real_1x1_png));
        assert!(!is_supported_vlm_image_bytes(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]));

        let mut valid_jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0];
        valid_jpeg.resize(16, 0);
        assert!(is_supported_vlm_image_bytes(&valid_jpeg));
        assert!(!is_supported_vlm_image_bytes(&[0xFF, 0xD8, 0xFF]));

        let mut valid_webp = b"RIFF\x00\x00\x00\x00WEBPVP8 ".to_vec();
        assert_eq!(valid_webp.len(), 16);
        assert!(is_supported_vlm_image_bytes(&valid_webp));
        assert!(!is_supported_vlm_image_bytes(b"RIFF\x00\x00\x00\x00WEBP"));
        valid_webp.truncate(12);
        assert!(!is_supported_vlm_image_bytes(&valid_webp));

        let mut valid_gif87 = b"GIF87a".to_vec();
        valid_gif87.resize(14, 0);
        let mut valid_gif89 = b"GIF89a".to_vec();
        valid_gif89.resize(14, 0);
        assert!(is_supported_vlm_image_bytes(&valid_gif87));
        assert!(is_supported_vlm_image_bytes(&valid_gif89));
        assert!(!is_supported_vlm_image_bytes(b"GIF87a"));
        assert!(!is_supported_vlm_image_bytes(b"GIF89a"));

        let mut valid_bmp = vec![0u8; 26];
        valid_bmp[0] = b'B';
        valid_bmp[1] = b'M';
        valid_bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
        assert!(is_supported_vlm_image_bytes(&valid_bmp));
        assert!(!is_supported_vlm_image_bytes(b"BM"));
        assert!(!is_supported_vlm_image_bytes(b"BM\x00\x00"));
        assert!(!is_supported_vlm_image_bytes(b"MZ\x90\x00"));
        assert!(!is_supported_vlm_image_bytes(b"plain text file"));

        // 3b. 截断魔数 "Qk0=" ("BM") 与 "/9j/" (FF D8 FF) 必须在发网前以 invalid_image_format 拦截
        let hit_counter = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let hit_srv = Arc::clone(&hit_counter);
        let (addr_trunc, _srv_trunc) = spawn_mock_server(1, move |_idx, _req, stream| {
            hit_srv.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            write_http_response(stream, "200 OK", &["Content-Type: application/json"], "{}");
        });
        for trunc_b64 in ["Qk0=", "/9j/"] {
            let rej = execute_vlm_recognize(
                &cfg,
                None,
                &json!({
                    "baseUrl": format!("http://{addr_trunc}/v1"),
                    "model": "gpt-4o",
                    "imageBase64": trunc_b64
                }),
            );
            assert!(!rej.success);
            assert_eq!(rej.error_code, "invalid_image_format");
        }
        assert_eq!(hit_counter.load(std::sync::atomic::Ordering::SeqCst), 0);

        // 4. data:image/png;base64, 前缀剥离并成功透传纯 base64 至服务端
        let (addr, _srv) = spawn_mock_server(1, move |_idx, req, stream| {
            assert!(req.contains("data:image/png;base64,iVBORw0KGgo"));
            assert!(!req.contains("data:image/png;base64,data:image/png;base64,"));
            let vlm = r#"{"choices":[{"message":{"content":"{\"lines\":[{\"text\":\"DataUrl OK\",\"bbox\":[0,0,1000,1000]}]}"}}]}"#;
            write_http_response(stream, "200 OK", &["Content-Type: application/json"], vlm);
        });
        let data_url_ok = execute_vlm_recognize(
            &cfg,
            None,
            &json!({
                "baseUrl": format!("http://{addr}/v1"),
                "model": "gpt-4o",
                "imageBase64": format!("data:image/png;base64,{synth_png_b64}")
            }),
        );
        assert!(data_url_ok.success, "data URL failed: {:?}", data_url_ok);
        assert_eq!(data_url_ok.text, "DataUrl OK");

        // 5. imagePath 传入文本文件或超过 16 MiB 的大文件均被拦截
        let tmp_dir = std::env::temp_dir().join(format!("t3k_vlm_sec_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();

        let txt_file = tmp_dir.join("secret.txt");
        std::fs::write(&txt_file, b"TOP_SECRET_CONFIG_TEXT").unwrap();
        let bad_file = execute_vlm_recognize(
            &cfg,
            None,
            &json!({
                "baseUrl": "https://api.openai.com/v1",
                "apiKey": "sk-test",
                "imagePath": txt_file.display().to_string()
            }),
        );
        assert!(!bad_file.success);
        assert_eq!(bad_file.error_code, "invalid_image_format");

        let big_file = tmp_dir.join("oversized.png");
        let f = std::fs::File::create(&big_file).unwrap();
        f.set_len((MAX_VLM_IMAGE_BYTES + 1) as u64).unwrap();
        drop(f);
        let too_big = execute_vlm_recognize(
            &cfg,
            None,
            &json!({
                "baseUrl": "https://api.openai.com/v1",
                "apiKey": "sk-test",
                "imagePath": big_file.display().to_string()
            }),
        );
        assert!(!too_big.success);
        assert_eq!(too_big.error_code, "image_too_large");

        // Base64 超限检查
        let oversized_b64 = "A".repeat(MAX_VLM_IMAGE_BYTES.div_ceil(3) * 4 + 8);
        let too_big_b64 = execute_vlm_recognize(
            &cfg,
            None,
            &json!({
                "baseUrl": "https://api.openai.com/v1",
                "apiKey": "sk-test",
                "imageBase64": oversized_b64
            }),
        );
        assert!(!too_big_b64.success);
        assert_eq!(too_big_b64.error_code, "image_too_large");

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn outbound_gateway_blocks_ssrf_and_remote_plaintext_endpoints() {
        let cfg = Arc::new(ConfigStore::new());
        let exec = WinHttpSingleEngineExecutor::new(Arc::clone(&cfg), None);
        let make_bad = |id: &str, kind: &str, base_url: &str, model: &str, api_key: &str| {
            let mut p = TranslationProfile::default();
            p.id = id.to_string();
            p.kind = kind.to_string();
            p.base_url = base_url.to_string();
            p.model = model.to_string();
            p.api_key = api_key.to_string();
            p
        };
        let mut settings = TranslationSettings::default();
        settings.profiles = vec![
            make_bad("bad_oai_http", PROVIDER_OPENAI_COMPATIBLE, "http://remote.example.com/v1", "gpt-4o", "sk-test"),
            make_bad("bad_claude_ssrf", PROVIDER_CLAUDE, "https://169.254.169.254/v1", "claude-3-5-sonnet", "sk-ant"),
            make_bad("bad_gem_meta", PROVIDER_GEMINI, "https://metadata.google.internal/v1beta", "gemini-2.0-flash", concat!("AIza", "SyTest123456")),
        ];

        for pid in ["bad_oai_http", "bad_claude_ssrf", "bad_gem_meta"] {
            let res = exec.translate_single(pid, "hello", "en", "zh-CN", &settings);
            assert!(!res.success, "expected rejection for {pid}");
            assert_eq!(res.error_code, "invalid_endpoint", "unexpected error for {pid}: {:?}", res);
        }

        let llm_exec = WinHttpLlmExecutor::new(Arc::clone(&cfg), None);
        let bad_spec = LlmEndpointSpec {
            available: true,
            endpoint_kind: LlmEndpointKind::OpenAiCompatible,
            full_url: "http://remote.example.com/v1/chat/completions".to_string(),
            model: "gpt-4o".to_string(),
            api_key: "sk-test".to_string(),
            timeout_ms: 8_000,
            ..Default::default()
        };
        let llm_out = llm_exec.complete(&bad_spec, "sys", "usr");
        assert!(!llm_out.success);
        assert_eq!(llm_out.error_code, "invalid_endpoint");

        let dict_out = execute_dictionary_lookup(
            &cfg,
            None,
            "hello",
            Some("https://169.254.169.254/entries/en"),
            3_000,
        );
        assert!(!dict_out.success);
        assert!(dict_out.error.starts_with("invalid_endpoint:"));
    }
