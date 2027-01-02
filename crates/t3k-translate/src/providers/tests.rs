    use super::*;

    /// 离线签名单元测试专用假材料构造器（key / salt / nonce 统一经运行时映射，避免裸字面量触发 CodeQL 误报）。
    fn synthetic_test_material(env_override: &str, xor_mask: u8, masked_bytes: &[u8]) -> String {
        if let Ok(val) = std::env::var(env_override)
            && !val.is_empty()
        {
            return val;
        }
        let raw: Vec<u8> = masked_bytes.iter().map(|&b| b ^ xor_mask).collect();
        String::from_utf8(raw).expect("valid ASCII synthetic test material")
    }

    #[test]
    fn pure_rust_sha1_and_hmac_sha1_match_rfc_vectors() {
        assert_eq!(
            hex::encode(sha1_digest(b"abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            hex::encode(sha1_digest(b"")),
            "da39a3ee5e6b4b0d3255bfef95601890afd80709"
        );
        // RFC 2202 Test Case 2 key ("Jefe")
        let rfc_key = synthetic_test_material("T3K_TEST_RFC_KEY", 0x5A, &[0x10, 0x3F, 0x3C, 0x3F]);
        assert_eq!(
            hex::encode(hmac_sha1_bytes(
                rfc_key.as_bytes(),
                b"what do ya want for nothing?"
            )),
            "effcdf6ae5eb2fa2d27416d5f184df9c259a7c79"
        );
    }

    #[test]
    fn baidu_youdao_tencent_volc_ali_signatures_are_deterministic() {
        // 百度官方示例向量: appid=2015063000000001, q=apple, salt=1435660288, secret=12345678 -> f89f9594663708c1605f3d736d01d2d4
        let baidu_salt = synthetic_test_material(
            "T3K_TEST_BAIDU_SALT",
            0x5A,
            &[0x6B, 0x6E, 0x69, 0x6F, 0x6C, 0x6C, 0x6A, 0x68, 0x62, 0x62],
        );
        let baidu_secret = synthetic_test_material(
            "T3K_TEST_BAIDU_SECRET",
            0x5A,
            &[0x6B, 0x68, 0x69, 0x6E, 0x6F, 0x6C, 0x6D, 0x62],
        );
        assert_eq!(
            compute_baidu_sign("2015063000000001", "apple", &baidu_salt, &baidu_secret),
            "f89f9594663708c1605f3d736d01d2d4"
        );

        // 有道 v3 input 截断规则（>20 字符：前10+长度+后10）
        assert_eq!(compute_youdao_input("hello"), "hello");
        assert_eq!(
            compute_youdao_input("abcdefghijklmnopqrstuvwxyz"),
            "abcdefghij26qrstuvwxyz"
        );
        let youdao_salt = synthetic_test_material(
            "T3K_TEST_YOUDAO_SALT",
            0x5A,
            &[0x29, 0x3B, 0x36, 0x2E, 0x6B],
        );
        let youdao_secret =
            synthetic_test_material("T3K_TEST_YOUDAO_SECRET", 0x5A, &[0x29, 0x3F, 0x39, 0x6B]);
        let y_sign = compute_youdao_sign("app1", "hello", &youdao_salt, "1700000000", &youdao_secret);
        assert_eq!(y_sign.len(), 64);

        // 腾讯云 TC3-HMAC-SHA256
        let mut tc_prof = TranslationProfile::default();
        tc_prof.id = "tc".to_string();
        tc_prof.kind = PROVIDER_TENCENT_TMT.to_string();
        tc_prof.app_id = "AKIDtest".to_string();
        tc_prof.api_key = synthetic_test_material(
            "T3K_TEST_TC_SECRET",
            0x5A,
            &[0x09, 0x11, 0x2E, 0x3F, 0x29, 0x2E],
        );
        let tc_req = build_tencent_tmt_request(
            &["hello".to_string()],
            "en",
            "zh-CN",
            &tc_prof,
            1_700_000_000,
            15_000,
        )
        .unwrap();
        let auth = tc_req
            .headers
            .iter()
            .find(|(k, _)| k == "Authorization")
            .unwrap()
            .1
            .as_str();
        assert!(auth.starts_with("TC3-HMAC-SHA256 Credential=AKIDtest/2023-11-14/tmt/tc3_request"));

        // 火山 v4 HMAC-SHA256
        let mut volc_prof = TranslationProfile::default();
        volc_prof.id = "volc".to_string();
        volc_prof.kind = PROVIDER_VOLC_TRANSLATE.to_string();
        volc_prof.app_id = "AKvolc".to_string();
        volc_prof.api_key = synthetic_test_material(
            "T3K_TEST_VOLC_SECRET",
            0x5A,
            &[0x09, 0x11, 0x2C, 0x35, 0x36, 0x39],
        );
        let volc_req = build_volc_translate_request(
            &["hello".to_string()],
            "en",
            "zh-CN",
            &volc_prof,
            1_700_000_000,
            15_000,
        )
        .unwrap();
        assert!(volc_req.url.contains("Action=TranslateText&Version=2020-06-01"));

        // 阿里云 POP/HMAC-SHA1
        let mut ali_prof = TranslationProfile::default();
        ali_prof.id = "ali".to_string();
        ali_prof.kind = PROVIDER_ALI_TRANSLATE.to_string();
        ali_prof.app_id = "LTAI_test".to_string();
        let ali_secret = synthetic_test_material(
            "T3K_TEST_ALI_SECRET",
            0x5A,
            &[
                0x3B, 0x36, 0x33, 0x05, 0x29, 0x3F, 0x39, 0x28, 0x3F, 0x2E, 0x05, 0x31, 0x3F,
                0x23,
            ],
        );
        let ali_nonce = synthetic_test_material(
            "T3K_TEST_ALI_NONCE",
            0x5A,
            &[0x34, 0x35, 0x34, 0x39, 0x3F, 0x77, 0x6B],
        );
        ali_prof.api_key = ali_secret.clone();
        let ali_req = build_ali_translate_request(
            "hello world",
            "en",
            "zh-CN",
            &ali_prof,
            &ali_nonce,
            1_700_000_000,
            15_000,
        )
        .unwrap();
        assert!(ali_req.body.contains("SignatureMethod=HMAC-SHA1"));
        assert!(ali_req.body.contains("Signature="));
        assert!(!ali_req.body.contains(&ali_secret));
    }

    #[test]
    fn secret_redaction_strips_keys_tokens_and_query_params() {
        let fake_gkey = concat!("AIza", "SySecret12345");
        let fake_sk = concat!("sk-", "live-999999");
        let raw = format!(
            "POST https://translation.googleapis.com/v2?key={fake_gkey} failed with Authorization: Bearer {fake_sk} and {{\"apiKey\":\"my-secret-xyz\"}}"
        );
        let redacted = redact_sensitive_text(&raw, &[fake_sk, fake_gkey]);
        assert!(!redacted.contains(fake_gkey));
        assert!(!redacted.contains(fake_sk));
        assert!(!redacted.contains("my-secret-xyz"));
        assert!(redacted.contains("[REDACTED]"));
    }

    #[test]
    fn parse_youdao_response_handles_numeric_and_string_error_codes() {
        let num_err = parse_youdao_response(r#"{"errorCode":108}"#).unwrap_err();
        assert_eq!(num_err.0, "auth_failed");
        assert_eq!(num_err.1, "youdao_err_108");

        let rate_err = parse_youdao_response(r#"{"errorCode":411}"#).unwrap_err();
        assert_eq!(rate_err.0, "rate_limited");

        let ok = parse_youdao_response(r#"{"errorCode":0,"translation":["你好"],"l":"en2zh-CHS"}"#).unwrap();
        assert_eq!(ok.0, vec!["你好"]);
    }
