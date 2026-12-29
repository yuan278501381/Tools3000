    use super::*;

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
        assert_eq!(
            hex::encode(hmac_sha1_bytes(
                b"Jefe",
                b"what do ya want for nothing?"
            )),
            "effcdf6ae5eb2fa2d27416d5f184df9c259a7c79"
        );
    }

    #[test]
    fn baidu_youdao_tencent_volc_ali_signatures_are_deterministic() {
        // 百度官方示例向量: appid=2015063000000001, q=apple, salt=1435660288, secret=12345678 -> f89f9594663708c1605f3d736d01d2d4
        assert_eq!(
            compute_baidu_sign("2015063000000001", "apple", "1435660288", "12345678"),
            "f89f9594663708c1605f3d736d01d2d4"
        );

        // 有道 v3 input 截断规则（>20 字符：前10+长度+后10）
        assert_eq!(compute_youdao_input("hello"), "hello");
        assert_eq!(
            compute_youdao_input("abcdefghijklmnopqrstuvwxyz"),
            "abcdefghij26qrstuvwxyz"
        );
        let y_sign = compute_youdao_sign("app1", "hello", "salt1", "1700000000", "sec1");
        assert_eq!(y_sign.len(), 64);

        // 腾讯云 TC3-HMAC-SHA256
        let tc_prof = TranslationProfile {
            id: "tc".to_string(),
            kind: PROVIDER_TENCENT_TMT.to_string(),
            app_id: "AKIDtest".to_string(),
            api_key: "SKtest".to_string(),
            ..Default::default()
        };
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
        let volc_prof = TranslationProfile {
            id: "volc".to_string(),
            kind: PROVIDER_VOLC_TRANSLATE.to_string(),
            app_id: "AKvolc".to_string(),
            api_key: "SKvolc".to_string(),
            ..Default::default()
        };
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
        let ali_prof = TranslationProfile {
            id: "ali".to_string(),
            kind: PROVIDER_ALI_TRANSLATE.to_string(),
            app_id: "LTAI_test".to_string(),
            api_key: "ali_secret_key".to_string(),
            ..Default::default()
        };
        let ali_req = build_ali_translate_request(
            "hello world",
            "en",
            "zh-CN",
            &ali_prof,
            "nonce-1",
            1_700_000_000,
            15_000,
        )
        .unwrap();
        assert!(ali_req.body.contains("SignatureMethod=HMAC-SHA1"));
        assert!(ali_req.body.contains("Signature="));
        assert!(!ali_req.body.contains("ali_secret_key"));
    }

    #[test]
    fn secret_redaction_strips_keys_tokens_and_query_params() {
        let raw = "POST https://translation.googleapis.com/v2?key=AIzaSySecret12345 failed with Authorization: Bearer sk-live-999999 and {\"apiKey\":\"my-secret-xyz\"}";
        let redacted = redact_sensitive_text(raw, &["sk-live-999999", "AIzaSySecret12345"]);
        assert!(!redacted.contains("AIzaSySecret12345"));
        assert!(!redacted.contains("sk-live-999999"));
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
