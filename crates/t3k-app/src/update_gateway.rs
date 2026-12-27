//! 更新网关真实 WinHTTP 检测、本地零 PII 盲分桶与 Ed25519/SHA-256 验签落地模块 (`update_gateway.rs`)。

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use t3k_config::ConfigStore;
use t3k_logging::{t3k_info, t3k_warn};
use t3k_update::{
    CURRENT_APP_VERSION, ReleaseSelectionInput, UpdateCheckProvider, UpdateStateSnapshot,
    build_gateway_latest_request, compute_file_sha256_hex, compute_utc_calendar_buckets,
    evaluate_halt_circuit_breaker, evaluate_release_selection_policy,
    extract_expected_sha256_for_asset, extract_gateway_policy_candidates,
    is_valid_local_rollout_seed, normalize_strict_release_tag, parse_strict_loopback_test_origin,
    validate_gateway_payload_json, verify_official_release_manifest,
    verify_release_manifest_with_key,
};

use crate::compliance_guard::ComplianceGuard;
use crate::http_client;

const DEFAULT_GATEWAY_ORIGIN: &str = "https://api.tools3000.org";

pub(crate) struct HttpUpdateCheckProvider {
    config: Arc<ConfigStore>,
    compliance: Arc<ComplianceGuard>,
    data_dir: PathBuf,
}

impl HttpUpdateCheckProvider {
    pub(crate) fn new(
        config: Arc<ConfigStore>,
        compliance: Arc<ComplianceGuard>,
        data_dir: PathBuf,
    ) -> Self {
        Self {
            config,
            compliance,
            data_dir,
        }
    }
}

fn generate_local_rollout_seed_hex() -> String {
    let mut seed = [0u8; 16];
    let now_ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x55AA_33CC_9911_77EF);
    let pid = std::process::id() as u64;
    let tid = std::thread::current().id();
    let tid_hash = format!("{tid:?}")
        .bytes()
        .fold(0x9E37_79B9_7F4A_7C15u64, |acc, b| acc.rotate_left(5) ^ (b as u64));
    let mut state = now_ns ^ (pid << 17) ^ tid_hash ^ 0xA076_1D64_78BD_642F;
    for chunk in seed.as_chunks_mut::<8>().0 {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        chunk.copy_from_slice(&z.to_le_bytes());
    }
    let mut hex = String::with_capacity(32);
    for b in seed {
        hex.push_str(&format!("{b:02x}"));
    }
    hex
}

pub(crate) fn ensure_local_rollout_seed(cfg: &ConfigStore) -> String {
    if let Some(existing) = cfg
        .get_value("/update/rolloutSeed")
        .and_then(|v| v.as_str().map(str::to_string))
        && is_valid_local_rollout_seed(&existing)
    {
        return existing;
    }
    let generated = generate_local_rollout_seed_hex();
    let _ = cfg.set_value("/update/rolloutSeed", Value::String(generated.clone()));
    generated
}

fn resolve_gateway_origin() -> String {
    if let Some(raw) = std::env::var_os("TOOLS3000_UPDATE_GATEWAY_URL")
        .and_then(|s| s.into_string().ok())
    {
        let trimmed = raw.trim();
        if !trimmed.is_empty()
            && let Some((_, _, valid_loopback)) = parse_strict_loopback_test_origin(trimmed)
        {
            return valid_loopback;
        }
    }
    DEFAULT_GATEWAY_ORIGIN.to_string()
}

fn resolve_effective_current_version() -> String {
    if let Some(raw) = std::env::var_os("TOOLS3000_TEST_CURRENT_VERSION")
        .and_then(|s| s.into_string().ok())
    {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    CURRENT_APP_VERSION.to_string()
}

fn select_release_asset(release_json: &Value, is_portable: bool) -> Option<(String, String)> {
    let assets = release_json.get("assets")?.as_array()?;
    let arch_needle = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    };
    let mut fallback: Option<(String, String)> = None;
    for a in assets {
        let name = a.get("name").and_then(Value::as_str).unwrap_or("");
        let url = a
            .get("browser_download_url")
            .and_then(Value::as_str)
            .unwrap_or("");
        if name.is_empty() || url.is_empty() {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".txt") || lower.ends_with(".sig") {
            continue;
        }
        if !lower.contains(arch_needle) {
            continue;
        }
        let matches_mode = if is_portable {
            lower.contains("portable") && lower.ends_with(".zip")
        } else {
            lower.contains("setup") && lower.ends_with(".exe")
        };
        if matches_mode {
            return Some((name.to_string(), url.to_string()));
        }
        if fallback.is_none() && (lower.ends_with(".zip") || lower.ends_with(".exe")) {
            fallback = Some((name.to_string(), url.to_string()));
        }
    }
    fallback
}

fn find_asset_url(release_json: &Value, exact_name: &str) -> Option<String> {
    release_json
        .get("assets")?
        .as_array()?
        .iter()
        .find(|a| a.get("name").and_then(Value::as_str) == Some(exact_name))
        .and_then(|a| a.get("browser_download_url").and_then(Value::as_str))
        .map(str::to_string)
}

impl UpdateCheckProvider for HttpUpdateCheckProvider {
    fn check(&self, force: bool, current: &UpdateStateSnapshot) -> UpdateStateSnapshot {
        let mut next = current.clone();
        let current_version = resolve_effective_current_version();
        next.current_version = current_version.clone();

        let seed_hex = ensure_local_rollout_seed(&self.config);

        if std::env::var_os("TOOLS3000_DISABLE_UPDATE_CHECK")
            .and_then(|s| s.into_string().ok())
            .is_some_and(|v| v.trim() == "1")
        {
            return next;
        }
        if self.compliance.is_airgap_mode_enabled(&self.config) {
            next.status = "airgapBlocked".to_string();
            return next;
        }
        let check_enabled = self.config.get_or("/general/checkUpdates", true);
        if !force && !check_enabled {
            return next;
        }

        let receive_beta = self.config.get_or("/general/receiveBetaUpdates", false);
        let anonymous_ping = self.config.get_or("/general/anonymousUpdatePing", true);
        let auto_download = self.config.get_or("/general/autoDownloadUpdates", false);
        let ui_lang = self
            .config
            .get_or("/general/language", "zh-CN".to_string());
        let dismissed = self
            .config
            .get_or("/update/dismissedVersion", String::new());
        let now_unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let today = compute_utc_calendar_buckets(now_unix);
        let last_day = self.config.get_or("/update/lastPingDay", String::new());
        let last_week = self.config.get_or("/update/lastPingWeek", String::new());
        let last_month = self.config.get_or("/update/lastPingMonth", String::new());
        let last_day_ver = self
            .config
            .get_or("/update/lastPingDayVersion", String::new());

        let pkg_channel = if current.is_portable
            || std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.join(".portable").is_file()))
                .unwrap_or(false)
        {
            next.is_portable = true;
            "portable"
        } else {
            "setup"
        };

        let spec = build_gateway_latest_request(&t3k_update::LatestRequestInput {
            current_version: &current_version,
            arch: if cfg!(target_arch = "aarch64") {
                "arm64"
            } else {
                "x64"
            },
            os_class: "w11",
            ui_lang: &ui_lang,
            pkg_channel,
            allow_anonymous_ping: anonymous_ping,
            today_buckets: &today,
            last_ping_day: &last_day,
            last_ping_week: &last_week,
            last_ping_month: &last_month,
            last_ping_day_version: &last_day_ver,
            os_primary_lang: "zh-CN",
            receive_beta_updates: receive_beta,
        });

        let origin = resolve_gateway_origin();
        let url = format!("{origin}{}", spec.query_path);
        let resp = match http_client::http_request("GET", &url, &[], None, 5_000, 1024 * 1024) {
            Ok(r) if (200..300).contains(&r.status_code) => r,
            Ok(r) => {
                next.status = "error".to_string();
                next.error = format!("HTTP {}", r.status_code);
                return next;
            }
            Err(err) => {
                next.status = "error".to_string();
                next.error = err;
                return next;
            }
        };

        let Ok(body_text) = String::from_utf8(resp.body) else {
            next.status = "error".to_string();
            next.error = "invalid UTF-8 gateway payload".to_string();
            return next;
        };
        if !validate_gateway_payload_json(&body_text) {
            next.status = "error".to_string();
            next.error = "gateway_payload_validation_failed".to_string();
            return next;
        }
        let Ok(doc) = serde_json::from_str::<Value>(&body_text) else {
            next.status = "error".to_string();
            next.error = "invalid gateway json".to_string();
            return next;
        };

        let (stable, rollout, beta, extra_halted) = extract_gateway_policy_candidates(&doc);
        let sel = evaluate_release_selection_policy(&ReleaseSelectionInput {
            current_version: current_version.clone(),
            receive_beta_updates: receive_beta,
            is_manual_check: force,
            local_rollout_seed: seed_hex,
            stable,
            rollout,
            beta,
            extra_halted_tags: extra_halted,
        });

        next.rollout_active = sel.rollout_active;
        next.rollout_percent = sel.rollout_percent;
        next.rollout_halted = sel.rollout_halted;

        if !current.latest_version.is_empty() {
            let halt_dec = evaluate_halt_circuit_breaker(
                &current.latest_version,
                &sel.halted_tags,
                0,
                true,
            );
            if halt_dec.should_revoke_staged {
                next.has_update = false;
                next.status = "halted".to_string();
                next.error = halt_dec.reason;
                return next;
            }
        }

        if !sel.has_selection || sel.selected_tag.is_empty() {
            next.has_update = false;
            next.status = "upToDate".to_string();
            return next;
        }

        let norm_tag = normalize_strict_release_tag(&sel.selected_tag);
        let effective_ver = if norm_tag.is_empty() {
            sel.selected_tag.clone()
        } else {
            norm_tag
        };
        if !force
            && !dismissed.is_empty()
            && normalize_strict_release_tag(&dismissed) == effective_ver
        {
            next.has_update = false;
            next.status = "dismissed".to_string();
            return next;
        }
        if !t3k_update::is_newer_strict_release_semver(&effective_ver, &current_version) {
            next.has_update = false;
            next.status = "upToDate".to_string();
            return next;
        }

        next.has_update = true;
        next.latest_version = effective_ver;
        next.status = "available".to_string();

        if let Ok(rel_json) = serde_json::from_str::<Value>(&sel.selected_json)
            && let Some((asset_name, dl_url)) = select_release_asset(&rel_json, pkg_channel == "portable")
        {
            if let Some(html_url) = rel_json.get("html_url").and_then(Value::as_str) {
                next.release_url = html_url.to_string();
            }
            next.asset_name = asset_name.clone();
            next.download_url = dl_url.clone();
            let _ = self
                .config
                .set_value("/update/downloadUrl", json!(dl_url.clone()));

            if auto_download {
                let updates_dir = self.data_dir.join("updates");
                let _ = std::fs::create_dir_all(&updates_dir);
                let dest = updates_dir.join(&asset_name);

                let sums_url = find_asset_url(&rel_json, "SHA256SUMS.txt");
                let sig_url = find_asset_url(&rel_json, "SHA256SUMS.txt.sig");
                if let (Some(su), Some(sigu)) = (sums_url, sig_url) {
                    if let (Ok(sums_r), Ok(sig_r)) = (
                        http_client::http_request("GET", &su, &[], None, 5_000, 1024 * 1024),
                        http_client::http_request("GET", &sigu, &[], None, 5_000, 64 * 1024),
                    ) && let Ok(sig_txt) = String::from_utf8(sig_r.body)
                    {
                        let test_pub_hex = std::env::var_os("TOOLS3000_TEST_ED25519_PUBKEY_HEX")
                            .and_then(|s| s.into_string().ok())
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty());
                        let sig_ok = if let Some(ref pub_hex) = test_pub_hex {
                            verify_release_manifest_with_key(
                                &sums_r.body,
                                &sig_txt,
                                "",
                                pub_hex,
                            )
                            .is_ok()
                        } else {
                            verify_official_release_manifest(&sums_r.body, &sig_txt).is_ok()
                        };

                        if !sig_ok {
                            t3k_warn!(
                                "更新清单 Ed25519 验签失败，拒绝下载版本 {}",
                                next.latest_version
                            );
                            next.status = "signatureInvalid".to_string();
                            next.error = "ed25519_invalid".to_string();
                            next.verification_detail = "ed25519_invalid".to_string();
                            return next;
                        }

                        if http_client::download_to_file(&dl_url, &dest, 30_000, 512 * 1024 * 1024)
                            .is_ok()
                        {
                            let actual_sha =
                                compute_file_sha256_hex(&dest).unwrap_or_default();
                            let sums_txt = String::from_utf8_lossy(&sums_r.body);
                            let expected_sha =
                                extract_expected_sha256_for_asset(&sums_txt, &asset_name);
                            if expected_sha
                                .as_deref()
                                .is_some_and(|exp| exp.eq_ignore_ascii_case(&actual_sha))
                            {
                                let _ = self.config.set_value(
                                    "/update/stagedInstallerPath",
                                    json!(dest.display().to_string()),
                                );
                                next.status = "downloaded".to_string();
                                next.progress = 100;
                                next.verification_detail = "ed25519_sha256_verified".to_string();
                                t3k_info!(
                                    "更新包下载并完成 Ed25519 + SHA-256 验签: version={}, file={}",
                                    next.latest_version,
                                    dest.display()
                                );
                            } else {
                                let _ = std::fs::remove_file(&dest);
                                next.status = "hashMismatch".to_string();
                                next.error = "sha256_mismatch".to_string();
                            }
                        }
                    }
                } else {
                    t3k_warn!("更新发布缺少 SHA256SUMS.txt / .sig，跳过自动下载");
                }
            }
        }

        next
    }
}
