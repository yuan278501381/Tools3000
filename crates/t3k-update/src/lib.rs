//! `t3k-update` — Tools3000 更新验签、单调信任棘轮、盲分桶灰度、Star 轻引导与三槽零隐私预览。

pub mod constants;
pub mod ed25519;
pub mod module;
pub mod rollout_policy;
pub mod star_prompt;
pub mod telemetry;
pub mod trust_policy;

pub use constants::{
    BUILTIN_MODULE_CATALOG_REV, CURRENT_APP_VERSION, ED25519_SIGNATURE_SCHEME,
    HALT_CIRCUIT_BREAKER_TIMEOUT_MS, OFFICIAL_RELEASE_ED25519_KEYS, OfficialReleaseEd25519Key,
    UPDATE_MODULE_ID,
};
pub use ed25519::{
    ReleaseManifestSignature, compute_file_sha256_hex, compute_sha256_hex, decode_base64_exact_64,
    decode_hex_32, extract_expected_sha256_for_asset, format_release_manifest_signature,
    is_canonical_scalar, parse_release_manifest_signature, verify_ed25519_signature,
    verify_official_release_manifest, verify_release_manifest_with_key,
    verify_release_manifest_with_keyring,
};
pub use module::{
    ChangelogLaunchDecision, NoopUpdateCheckProvider, UpdateCheckProvider, UpdateFeatureModule,
    UpdateService, UpdateStateSnapshot, evaluate_changelog_on_startup,
};
pub use rollout_policy::{
    DownloadSpeedMonitor, HaltCircuitBreakerDecision, PreReleaseChannel, ReleaseCandidateMeta,
    ReleaseSelectionInput, ReleaseSelectionResult, StrictSemVer, can_reuse_partial,
    compare_strict_release_semver, compute_rollout_bucket, evaluate_halt_circuit_breaker,
    evaluate_release_selection_policy, extract_gateway_policy_candidates,
    is_newer_strict_release_semver, is_strict_prerelease_semver, is_tag_in_normalized_list,
    is_valid_local_rollout_seed, matches_resume_range, normalize_strict_release_tag,
    parse_strict_loopback_test_origin, parse_strict_release_semver, parse_strict_semver,
    validate_gateway_payload_json,
};
pub use star_prompt::{
    StarPromptDecision, StarPromptPolicyInput, StarPromptTransition, apply_star_prompt_action,
    evaluate_star_prompt_policy, normalize_star_prompt_state,
};
pub use telemetry::{
    EnvInsightSnapshot, GatewayPingSpec, LatestRequestInput, ModInsightSnapshot,
    PrivacyPingPreview, PrivacyPingPreviewContext, UtcCalendarBuckets, build_gateway_env_request,
    build_gateway_latest_request, build_gateway_mod_request, build_privacy_ping_preview,
    classify_disk_topology, classify_dpi_scale_bucket, classify_index_scale_bucket,
    classify_monitor_count_bucket, classify_ram_bucket, classify_windows_os_class,
    compute_utc_calendar_buckets, is_steady_state_reached, is_valid_gateway_os_class,
    is_whitelisted_module_shortcode, normalize_gateway_lang_code, normalize_ocr_backend_bucket,
    parse_server_utc_buckets_header, resolve_initial_first_seen_unix,
    steady_state_remaining_seconds,
};
pub use trust_policy::{
    AuthoritativeManifestState, HostAuthenticodeTier, ManifestFetchStatus, TargetAuthenticodeState,
    UpdateTrustDecision, UpdateTrustPolicyInput, classify_manifest_http_fetch,
    evaluate_update_trust_policy, is_terminal_update_failure, needs_manifest_or_signature_fetch,
};

/// 流式计算已打开只读句柄的 64 位小写 SHA-256 十六进制摘要（避免二次按路径重开导致 TOCTOU）。
pub fn compute_reader_sha256_hex<R: std::io::Read>(reader: &mut R) -> std::io::Result<String> {
    use sha2::{Digest, Sha256};

    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65_536];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ed25519_dalek::{Signer, SigningKey};
    use serde_json::json;
    use t3k_config::ConfigStore;
    use t3k_extension_sdk::{ModuleRegistry, ModuleState, RpcRequest};

    use super::*;

    #[test]
    fn ed25519_rfc8032_strict_rejects_malleable_scalar_and_verifies_key_rotation() {
        // 使用确定性测试私钥签发 SHA256SUMS.txt 并验证严格 RFC 8032 验签与 S >= L 防延展性
        let secret = [0x42u8; 32];
        let signing_key = SigningKey::from_bytes(&secret);
        let pub_hex = hex::encode(signing_key.verifying_key().to_bytes());
        let manifest = b"abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789  Tools3000-1.7.25-Setup.exe\n";

        let sig = signing_key.sign(manifest);
        let sig_bytes = sig.to_bytes();
        assert!(verify_ed25519_signature(
            manifest,
            &sig_bytes,
            signing_key.verifying_key().as_bytes()
        ));

        // 延展性攻击构造：将 S 加上群阶 L（模 2^256，必满足 S' >= L）
        let mut malleable = sig_bytes;
        let mut carry = 0u16;
        for i in 0..32 {
            let sum = u16::from(malleable[32 + i])
                + u16::from(constants::ED25519_GROUP_ORDER_L_LE[i])
                + carry;
            malleable[32 + i] = (sum & 0xFF) as u8;
            carry = sum >> 8;
        }
        let mut s_mut = [0u8; 32];
        s_mut.copy_from_slice(&malleable[32..64]);
        assert!(!is_canonical_scalar(&s_mut));
        assert!(!verify_ed25519_signature(
            manifest,
            &malleable,
            signing_key.verifying_key().as_bytes()
        ));

        // 测试公钥轮换表验证与内置 t3k-rel-2026 公钥有效性
        let sig_text = format_release_manifest_signature("t3k-test-2026", &sig_bytes);
        assert!(
            verify_release_manifest_with_key(manifest, &sig_text, "t3k-test-2026", &pub_hex)
                .is_ok()
        );
        assert_eq!(
            verify_official_release_manifest(manifest, &sig_text),
            Err("ed25519_key_unknown")
        );

        let official = &OFFICIAL_RELEASE_ED25519_KEYS[0];
        assert_eq!(official.key_id, "t3k-rel-2026");
        assert!(decode_hex_32(official.public_key_hex).is_some());

        // 篡改清单任意字节必须被拒绝
        let mut tampered = manifest.to_vec();
        tampered[0] ^= 0x01;
        assert_eq!(
            verify_release_manifest_with_key(&tampered, &sig_text, "t3k-test-2026", &pub_hex),
            Err("ed25519_invalid")
        );

        // SHA-256 资产提取与真实文件 SHA-256 校验
        let expected = extract_expected_sha256_for_asset(
            std::str::from_utf8(manifest).unwrap(),
            "Tools3000-1.7.25-Setup.exe",
        );
        assert_eq!(
            expected.as_deref(),
            Some("abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789")
        );

        let tmp_file = std::env::temp_dir().join(format!(
            "t3k_update_sha256_test_{}.bin",
            std::process::id()
        ));
        let payload = b"tools3000-release-payload";
        std::fs::write(&tmp_file, payload).unwrap();
        let actual_hex = compute_file_sha256_hex(&tmp_file).unwrap();
        assert_eq!(actual_hex, compute_sha256_hex(payload));
        assert_eq!(actual_hex.len(), 64);
        let _ = std::fs::remove_file(&tmp_file);
    }

    #[test]
    fn trust_policy_enforces_monotonic_ratchet_and_issue_420_transient_sig_preservation() {
        // 1. PublicCA 签名宿主严禁降级至无 CA 的 .exe（即使 Ed25519 有效也不允许降级）
        let downgrade = UpdateTrustPolicyInput {
            is_exe: true,
            require_signature: true,
            sha256_checked: true,
            sha256_matched: true,
            ed25519_sig_present: true,
            ed25519_sig_valid: true,
            host_tier: HostAuthenticodeTier::PublicCaTrusted,
            target_auth_state: TargetAuthenticodeState::Unsigned,
            ..Default::default()
        };
        let dec = evaluate_update_trust_policy(&downgrade);
        assert!(!dec.allowed);
        assert!(dec.terminal_failure);
        assert_eq!(dec.detail, "host_trusted_downgrade_blocked");

        // 2. #420 核心不变量：.sig 拉取瞬态超时/5xx 绝不误判为终态 target_no_signature，且保留 .part
        let transient_420 = UpdateTrustPolicyInput {
            is_exe: true,
            require_signature: true,
            sha256_checked: true,
            sha256_matched: true,
            ed25519_sig_present: false,
            ed25519_sig_valid: false,
            ed25519_sig_fetch_transient_failure: true,
            host_tier: HostAuthenticodeTier::Unsigned,
            target_auth_state: TargetAuthenticodeState::Unsigned,
            ..Default::default()
        };
        let dec_420 = evaluate_update_trust_policy(&transient_420);
        assert!(!dec_420.allowed);
        assert!(!dec_420.terminal_failure);
        assert!(dec_420.preserve_downloaded_asset);
        assert_eq!(dec_420.error_code, "signatureFetchFailed");
        assert_eq!(dec_420.detail, "ed25519_sig_fetch_transient");
        assert!(!is_terminal_update_failure(&dec_420.error_code, &dec_420.detail));

        // #420 补拉判定：即使已拿到 expected_sha256，只要未确认 404 仍须补拉 .sig
        let st = AuthoritativeManifestState {
            expected_sha256: "a".repeat(64),
            ed25519_sig_present: false,
            ed25519_sig_not_found: false,
            ..Default::default()
        };
        assert!(needs_manifest_or_signature_fetch(&st));

        // 3. 确定性 Ed25519 验签失败立即熔断
        let bad_sig = UpdateTrustPolicyInput {
            is_exe: true,
            require_signature: true,
            sha256_checked: true,
            sha256_matched: true,
            ed25519_sig_present: true,
            ed25519_sig_valid: false,
            ed25519_fail_reason: "ed25519_invalid".to_string(),
            ..Default::default()
        };
        let dec_bad = evaluate_update_trust_policy(&bad_sig);
        assert!(!dec_bad.allowed);
        assert!(dec_bad.terminal_failure);
        assert!(!dec_bad.preserve_downloaded_asset);
        assert!(is_terminal_update_failure(&dec_bad.error_code, &dec_bad.detail));
    }

    #[test]
    fn semver_ordering_blind_bucketing_and_halted_circuit_breaker() {
        assert!(compare_strict_release_semver("1.8.0", "1.8.0-rc.1") > 0);
        assert!(compare_strict_release_semver("1.8.0-rc.1", "1.8.0-beta.2") > 0);
        assert!(compare_strict_release_semver("1.8.0-beta.2", "1.8.0-alpha.9") > 0);
        assert!(parse_strict_semver("../1.8.0").is_none());

        let seed = "0123456789abcdef0123456789abcdef";
        assert!(is_valid_local_rollout_seed(seed));
        let b1 = compute_rollout_bucket(seed, "v1.8.0");
        let b2 = compute_rollout_bucket(seed, "1.8.0");
        assert_eq!(b1, b2);
        assert!(b1 < 100);

        let stable = ReleaseCandidateMeta {
            tag_name: "v1.7.25".to_string(),
            raw_json: r#"{"tag_name":"v1.7.25"}"#.to_string(),
            release_url: "https://github.com/yuan278501381/tools3000/releases/tag/v1.7.25".to_string(),
            ..Default::default()
        };
        let rollout_halted = ReleaseCandidateMeta {
            tag_name: "v1.8.0".to_string(),
            raw_json: r#"{"tag_name":"v1.8.0"}"#.to_string(),
            halted: true,
            halt_reason: "critical_regression".to_string(),
            percent: 50,
            ..Default::default()
        };
        let sel = evaluate_release_selection_policy(&ReleaseSelectionInput {
            current_version: "1.7.24".to_string(),
            local_rollout_seed: seed.to_string(),
            stable,
            rollout: rollout_halted,
            ..Default::default()
        });
        assert!(sel.has_selection);
        assert_eq!(sel.selected_tag, "v1.7.25");
        assert!(sel.rollout_halted);
        assert!(is_tag_in_normalized_list("1.8.0", &sel.halted_tags));

        // 5 秒熔断裁决
        let cb = evaluate_halt_circuit_breaker("v1.8.0", &sel.halted_tags, 120, true);
        assert!(cb.should_revoke_staged);
        let cb_timeout = evaluate_halt_circuit_breaker("v1.7.25", &sel.halted_tags, 5000, false);
        assert!(cb_timeout.timed_out_fail_open);
    }

    #[test]
    fn star_prompt_policy_thresholds_negative_cooldown_and_lifetime_cap() {
        let now = 1_760_000_000i64;
        let base = StarPromptPolicyInput {
            now_unix: now,
            first_seen_unix: now - 15 * 86_400,
            active_days: 5,
            core_action_count: 10,
            check_updates_enabled: true,
            ..Default::default()
        };
        let first = evaluate_star_prompt_policy(&base);
        assert!(first.should_show_banner);
        assert!(first.can_snooze_again);

        // 装机不足 14 天 -> 抑制
        let too_new = StarPromptPolicyInput {
            first_seen_unix: now - 10 * 86_400,
            ..base.clone()
        };
        assert_eq!(
            evaluate_star_prompt_policy(&too_new).suppression_reason,
            "installed_days_below_threshold"
        );

        // 近 7 天有更新错误 -> 避让
        let recent_err = StarPromptPolicyInput {
            last_update_error_unix: now - 3 * 86_400,
            ..base.clone()
        };
        assert_eq!(
            evaluate_star_prompt_policy(&recent_err).suppression_reason,
            "recent_update_error"
        );

        // 第 1 次 snooze 满 30 天 -> 允许第 2 次（最后一次），can_snooze_again == false
        let second = StarPromptPolicyInput {
            state: "snoozed".to_string(),
            snooze_count: 1,
            last_snoozed_unix: now - 31 * 86_400,
            ..base.clone()
        };
        let dec_second = evaluate_star_prompt_policy(&second);
        assert!(dec_second.should_show_banner);
        assert!(!dec_second.can_snooze_again);

        // 超过 2 次 -> 永久静默
        let capped = StarPromptPolicyInput {
            state: "snoozed".to_string(),
            snooze_count: 2,
            last_snoozed_unix: now - 40 * 86_400,
            ..base
        };
        assert_eq!(
            evaluate_star_prompt_policy(&capped).suppression_reason,
            "max_shows_reached"
        );
    }

    #[test]
    fn telemetry_three_slots_are_strictly_decoupled_and_read_only() {
        let store = ConfigStore::new();
        let now = 1_760_000_000i64;
        store
            .set_value(constants::CFG_FIRST_SEEN_UNIX, json!(now - 80 * 3_600))
            .unwrap();
        let env_snap = EnvInsightSnapshot {
            disk_topology: "ssd".to_string(),
            monitor_bucket: "2".to_string(),
            dpi_bucket: "125_150".to_string(),
            ram_bucket: "32".to_string(),
            theme: "dark".to_string(),
            elevated: false,
        };
        let mod_snap = ModInsightSnapshot {
            enabled_module_codes: vec!["clip".to_string(), "gst".to_string(), "evil_code".to_string()],
            ocr_backend: "winml_gpu".to_string(),
            index_scale: "lt500k".to_string(),
            catalog_rev: BUILTIN_MODULE_CATALOG_REV,
        };
        let preview = build_privacy_ping_preview(
            &store,
            &PrivacyPingPreviewContext {
                now_unix: now,
                arch: "x64",
                os_class: "w11",
                ui_lang: "zh-CN",
                os_primary_lang: "zh-CN",
                pkg_channel: "setup",
                env_snap: &env_snap,
                mod_snap: &mod_snap,
            },
        );

        assert!(preview.latest_url.contains("/v1/latest?"));
        assert!(preview.env_url.contains("/v1/env?"));
        assert!(preview.mod_url.contains("/v1/mod?"));
        // 严禁跨槽关联键
        assert!(!preview.env_url.contains("v="));
        assert!(!preview.env_url.contains("f="));
        assert!(!preview.mod_url.contains("v="));
        assert!(!preview.mod_url.contains("ram="));
        assert!(!preview.mod_url.contains("evil_code"));
        assert!(preview.latest_url.contains("&v="));
        assert!(!preview.latest_url.contains("ram="));
        assert!(!preview.latest_url.contains("ocr="));
    }

    #[test]
    fn feature_module_registers_lazy_and_dispatches_app_rpcs() {
        let store = Arc::new(ConfigStore::new());
        let svc = Arc::new(UpdateService::new(store));
        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(UpdateFeatureModule::new(svc)))
            .expect("register update module");

        assert_eq!(reg.state_of(UPDATE_MODULE_ID), Some(ModuleState::Registered));
        let resp = reg.dispatch_rpc(&RpcRequest {
            method: "app.getVersion".to_string(),
            trace_id: "trace-upd-1".to_string(),
            payload: json!({}),
        });
        assert!(resp.ok);
        assert_eq!(reg.state_of(UPDATE_MODULE_ID), Some(ModuleState::Active));
        assert_eq!(
            resp.data.unwrap().get("version").and_then(|v| v.as_str()),
            Some(CURRENT_APP_VERSION)
        );
    }
}
