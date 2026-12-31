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
        let mut settings = TranslationSettings {
            profiles: vec![TranslationProfile {
                id: "cred_iso".to_string(),
                kind: PROVIDER_OPENAI_COMPATIBLE.to_string(),
                base_url: format!("http://{addr}/v1"),
                model: "gpt-4o-mini".to_string(),
                api_key: "sk-valid-key".to_string(),
                enabled: true,
                ..Default::default()
            }],
            ..Default::default()
        };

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
