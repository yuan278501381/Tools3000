//! 更新网关真实 WinHTTP 检测、2-3 级降级回退（GitHub Releases API + HTML Redirect / Scoop）、
//! 本地零 PII 盲分桶水位回写与 Ed25519/SHA-256 韧性续传验签落地模块 (`update_gateway.rs`)。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use t3k_config::ConfigStore;
use t3k_logging::{t3k_info, t3k_warn};
use t3k_system::fs_atomic::atomic_write_str;
use t3k_update::trust_policy::{
    AuthoritativeManifestState, HostAuthenticodeTier, TargetAuthenticodeState,
    UpdateTrustPolicyInput, evaluate_update_trust_policy, needs_manifest_or_signature_fetch,
};
use t3k_update::{
    CURRENT_APP_VERSION, ReleaseSelectionInput, ReleaseSelectionResult, UpdateCheckProvider,
    UpdateStateSnapshot, UtcCalendarBuckets, build_gateway_latest_request, compute_file_sha256_hex,
    compute_utc_calendar_buckets, evaluate_halt_circuit_breaker,
    evaluate_release_selection_policy, extract_gateway_policy_candidates,
    is_newer_strict_release_semver, is_strict_prerelease_semver, is_valid_local_rollout_seed,
    normalize_strict_release_tag, validate_gateway_payload_json,
};
#[cfg(any(test, feature = "test-hooks"))]
use t3k_update::parse_strict_loopback_test_origin;

use crate::compliance_guard::ComplianceGuard;
use crate::http_client::{self, DownloadCancelToken, HttpRequestOptions};
use crate::rpc_domains::resilient_downloader::{
    MirrorRegion, ResilientDownloadOptions, atomic_move_part_to_dest, download_to_part_file,
    set_session_preferred_region,
};
use crate::rpc_domains::update_ops::{
    build_update_download_mirrors, clear_staged_installer_state,
    fetch_authoritative_manifest_multi_source, is_path_inside_updates_dir,
    is_trusted_release_download_url, persist_staged_installer_state,
};

const DEFAULT_GATEWAY_ORIGIN: &str = "https://api.tools3000.org";
const GITHUB_RELEASES_LATEST_API: &str =
    "https://api.github.com/repos/yuan278501381/Tools3000/releases/latest";
const GITHUB_RELEASES_LIST_API: &str =
    "https://api.github.com/repos/yuan278501381/Tools3000/releases?per_page=10";
const GITHUB_RELEASES_LATEST_HTML: &str =
    "https://github.com/yuan278501381/Tools3000/releases/latest";
const SCOOP_MANIFEST_URL: &str =
    "https://raw.githubusercontent.com/yuan278501381/Tools3000/main/bucket/tools3000.json";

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

fn resolve_gateway_origin() -> (String, bool) {
    #[cfg(any(test, feature = "test-hooks"))]
    if let Some(raw) = std::env::var_os("TOOLS3000_UPDATE_GATEWAY_URL")
        .and_then(|s| s.into_string().ok())
    {
        let trimmed = raw.trim();
        if !trimmed.is_empty()
            && let Some((_, _, valid_loopback)) = parse_strict_loopback_test_origin(trimmed)
        {
            return (valid_loopback, true);
        }
    }
    (DEFAULT_GATEWAY_ORIGIN.to_string(), false)
}

/// 解析网关响应头 `X-T3K-UTC-Buckets`（兼容 `day=...,week=...,month=...` 或 JSON）并在发送成功后回写本地水位。
fn persist_ping_watermarks(
    cfg: &ConfigStore,
    current_version: &str,
    fallback_buckets: &UtcCalendarBuckets,
    header_val: Option<&str>,
    sent_day: bool,
    sent_week: bool,
    sent_month: bool,
) {
    let mut day = fallback_buckets.day.clone();
    let mut week = fallback_buckets.week.clone();
    let mut month = fallback_buckets.month.clone();

    if let Some(raw) = header_val.map(str::trim).filter(|s| !s.is_empty()) {
        if raw.starts_with('{')
            && let Ok(v) = serde_json::from_str::<Value>(raw)
        {
            if let Some(d) = v.get("day").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                day = d.to_string();
            }
            if let Some(w) = v.get("week").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                week = w.to_string();
            }
            if let Some(m) = v.get("month").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                month = m.to_string();
            }
        } else if !raw.contains('=') {
            // 兼容官方边缘网关 X-Tools3000-Utc-Buckets: "YYYY-MM-DD,YYYY-Www,YYYY-MM"
            let parts: Vec<&str> = raw.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
            if parts.len() == 3 {
                day = parts[0].to_string();
                week = parts[1].to_string();
                month = parts[2].to_string();
            }
        } else {
            for part in raw.split([',', ';', ' ']) {
                let Some((k, v)) = part.trim().split_once('=') else {
                    continue;
                };
                let val = v.trim();
                if val.is_empty() {
                    continue;
                }
                match k.trim().to_ascii_lowercase().as_str() {
                    "day" | "d" => day = val.to_string(),
                    "week" | "w" => week = val.to_string(),
                    "month" | "m" => month = val.to_string(),
                    _ => {}
                }
            }
        }
    }

    if sent_day && !day.is_empty() {
        let _ = cfg.set_value("/update/lastPingDay", json!(day));
        let _ = cfg.set_value("/update/lastPingDayVersion", json!(current_version));
    }
    if sent_week && !week.is_empty() {
        let _ = cfg.set_value("/update/lastPingWeek", json!(week));
    }
    if sent_month && !month.is_empty() {
        let _ = cfg.set_value("/update/lastPingMonth", json!(month));
    }
}

/// 根据版本号合成标准 GitHub Release 元数据对象（严格对齐 release.yml 官方命名契约）。
fn synthesize_release_json_from_tag(raw_tag: &str) -> Option<Value> {
    let norm = normalize_strict_release_tag(raw_tag);
    if norm.is_empty() {
        return None;
    }
    let tag_v = if norm.starts_with('v') {
        norm.clone()
    } else {
        format!("v{norm}")
    };
    let ver = tag_v.trim_start_matches('v');
    let base = format!("https://github.com/yuan278501381/Tools3000/releases/download/{tag_v}");
    let (setup_name, portable_name) = if cfg!(target_arch = "aarch64") {
        (
            format!("Tools3000-{tag_v}-Setup-arm64.exe"),
            format!("Tools3000-{tag_v}-win-arm64-portable.zip"),
        )
    } else {
        (
            format!("Tools3000-{tag_v}-Setup.exe"),
            format!("Tools3000-{tag_v}-win-x64-portable.zip"),
        )
    };
    Some(json!({
        "tag_name": tag_v,
        "name": format!("Tools3000 {ver}"),
        "html_url": format!("https://github.com/yuan278501381/Tools3000/releases/tag/{tag_v}"),
        "prerelease": ver.contains('-'),
        "assets": [
            {
                "name": setup_name,
                "browser_download_url": format!("{base}/{setup_name}"),
            },
            {
                "name": portable_name,
                "browser_download_url": format!("{base}/{portable_name}"),
            },
            {
                "name": "SHA256SUMS.txt",
                "browser_download_url": format!("{base}/SHA256SUMS.txt"),
            },
            {
                "name": "SHA256SUMS.txt.sig",
                "browser_download_url": format!("{base}/SHA256SUMS.txt.sig"),
            },
        ]
    }))
}

/// 2 级降级：直连 GitHub Releases API；3 级零限流降级：HTML `releases/latest` 302 Redirect -> Scoop manifest。
fn fallback_fetch_release_tier2_tier3(
    receive_beta: bool,
    opts: &HttpRequestOptions,
) -> Option<(String, Value, &'static str)> {
    // 2 级：GitHub Releases API
    let api_url = if receive_beta {
        GITHUB_RELEASES_LIST_API
    } else {
        GITHUB_RELEASES_LATEST_API
    };
    if let Ok(resp) = http_client::http_request_with_options(
        "GET",
        api_url,
        &[
            ("Accept", "application/vnd.github+json"),
            ("X-GitHub-Api-Version", "2022-11-28"),
        ],
        None,
        opts,
    ) && (200..300).contains(&resp.status_code)
        && let Ok(val) = serde_json::from_slice::<Value>(&resp.body)
    {
        let chosen = if receive_beta {
            val.as_array().and_then(|arr| {
                let mut best: Option<(String, Value)> = None;
                for item in arr {
                    if item.get("draft").and_then(Value::as_bool).unwrap_or(false) {
                        continue;
                    }
                    let tag = item
                        .get("tag_name")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let norm = normalize_strict_release_tag(tag);
                    if norm.is_empty() {
                        continue;
                    }
                    if best
                        .as_ref()
                        .is_none_or(|(b_ver, _)| is_newer_strict_release_semver(&norm, b_ver))
                    {
                        best = Some((norm, item.clone()));
                    }
                }
                best
            })
        } else {
            val.get("tag_name")
                .and_then(Value::as_str)
                .map(normalize_strict_release_tag)
                .filter(|t| !t.is_empty())
                .map(|t| (t, val))
        };
        if let Some((ver, rel)) = chosen {
            return Some((ver, rel, "github_api_tier2"));
        }
    }

    // 3 级 A：GitHub HTML `/releases/latest` 302 Location（0 API 限流）
    if let Ok(ext) = http_client::http_request_extended(
        "GET",
        GITHUB_RELEASES_LATEST_HTML,
        &[],
        None,
        opts,
        false,
        &[],
    ) && (300..400).contains(&ext.status_code)
        && !ext.location.trim().is_empty()
        && let Some((_, tag_part)) = ext.location.rsplit_once("/releases/tag/")
    {
        let raw_tag = tag_part.split(['?', '#']).next().unwrap_or(tag_part);
        if let Some(synth) = synthesize_release_json_from_tag(raw_tag) {
            let norm = normalize_strict_release_tag(raw_tag);
            if !norm.is_empty() {
                return Some((norm, synth, "github_redirect_tier3"));
            }
        }
    }

    // 3 级 B：Scoop 清单零限流回退
    if let Ok(resp) = http_client::http_request_with_options(
        "GET",
        SCOOP_MANIFEST_URL,
        &[("Accept", "application/json")],
        None,
        opts,
    ) && (200..300).contains(&resp.status_code)
        && let Ok(doc) = serde_json::from_slice::<Value>(&resp.body)
        && let Some(ver) = doc.get("version").and_then(Value::as_str)
        && let Some(synth) = synthesize_release_json_from_tag(ver)
    {
        let norm = normalize_strict_release_tag(ver);
        if !norm.is_empty() {
            return Some((norm, synth, "scoop_manifest_tier3"));
        }
    }

    None
}

fn resolve_effective_current_version() -> String {
    #[cfg(any(test, feature = "test-hooks"))]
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

fn parse_strict_semver_tuple(raw: &str) -> Option<(String, u64, u64, u64, bool)> {
    let norm = normalize_strict_release_tag(raw);
    if norm.is_empty() {
        return None;
    }
    let clean = norm.trim_start_matches(['v', 'V']).to_string();
    let core = clean.split('-').next()?;
    let mut parts = core.split('.');
    let major: u64 = parts.next()?.parse().ok()?;
    let minor: u64 = parts.next()?.parse().ok()?;
    let patch: u64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    let is_pre = is_strict_prerelease_semver(&clean);
    Some((clean, major, minor, patch, is_pre))
}

/// 判定启动期跨主/次版本或进入严格 SemVer 预发布（Beta/RC）前是否应执行自动冷备份。
pub(crate) fn should_create_pre_upgrade_backup(
    previous_version: &str,
    current_version: &str,
) -> bool {
    let Some((prev_clean, prev_major, prev_minor, _, _)) = parse_strict_semver_tuple(previous_version)
    else {
        return false;
    };
    let Some((cur_clean, cur_major, cur_minor, _, cur_is_pre)) =
        parse_strict_semver_tuple(current_version)
    else {
        return false;
    };
    if prev_clean == cur_clean {
        return false;
    }
    cur_major != prev_major || cur_minor != prev_minor || cur_is_pre
}

/// 在指定 `data_dir` 下执行跨版本/进入 Beta 前置幂等冷备份（绝不覆写 `/app/lastSeenVersion`）。
pub(crate) fn ensure_pre_upgrade_cold_backup_for_versions(
    data_dir: &Path,
    previous_version: &str,
    current_version: &str,
) {
    if !should_create_pre_upgrade_backup(previous_version, current_version) {
        return;
    }
    let Some((prev_clean, ..)) = parse_strict_semver_tuple(previous_version) else {
        return;
    };
    let Some((cur_clean, ..)) = parse_strict_semver_tuple(current_version) else {
        return;
    };

    let backup_dir = data_dir
        .join("backups")
        .join(format!("pre-upgrade-v{prev_clean}-to-v{cur_clean}"));
    let meta_path = backup_dir.join("backup_meta.json");
    if meta_path.is_file() {
        return;
    }

    const MAX_BACKUP_FILE_BYTES: u64 = 32 * 1024 * 1024;
    const CANDIDATE_FILES: &[&str] = &[
        "config/config.json",
        "config.json",
        "clipboard/clipboard.db",
        "clipboard/history.bin",
        "clipboard/index.json",
        "todo/todo.db",
    ];

    let mut copied_files = Vec::new();
    for &rel in CANDIDATE_FILES {
        let src = data_dir.join(rel);
        let Ok(meta) = std::fs::metadata(&src) else {
            continue;
        };
        if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_BACKUP_FILE_BYTES {
            continue;
        }
        let dst = backup_dir.join(rel);
        if let Some(parent) = dst.parent()
            && std::fs::create_dir_all(parent).is_err()
        {
            continue;
        }
        if std::fs::copy(&src, &dst).is_ok() {
            copied_files.push(rel.to_string());
        }
    }

    if copied_files.is_empty() {
        let _ = std::fs::remove_dir_all(&backup_dir);
        return;
    }

    let created_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let meta_doc = json!({
        "schemaVersion": 1,
        "previousVersion": prev_clean,
        "currentVersion": cur_clean,
        "createdUnix": created_unix,
        "files": copied_files,
    });
    if let Ok(raw) = serde_json::to_string_pretty(&meta_doc)
        && let Err(err) = atomic_write_str(&meta_path, &raw)
    {
        t3k_warn!("[WARN] 写入预升级冷备份元数据失败: {err}");
    } else {
        t3k_info!(
            "[OK] 已生成跨版本预升级冷备份: {}",
            backup_dir.display()
        );
    }
}

/// 启动期检查 `/app/lastSeenVersion` 与当前运行版本，按需幂等创建冷备份。
pub(crate) fn ensure_startup_pre_upgrade_cold_backup(data_dir: &Path, config: &ConfigStore) {
    let prev = config.get_or(t3k_update::constants::CFG_LAST_SEEN_VERSION, String::new());
    if prev.trim().is_empty() {
        return;
    }
    let cur = resolve_effective_current_version();
    ensure_pre_upgrade_cold_backup_for_versions(data_dir, &prev, &cur);
}

/// 按官方命名契约精确匹配安装包或便携包（杜绝 x64 漏选 `Tools3000-vX.Y.Z-Setup.exe` 与安装/便携交叉误配）。
pub(crate) fn select_release_asset_for_arch(
    release_json: &Value,
    is_portable: bool,
    is_arm64: bool,
) -> Option<(String, String)> {
    let assets = release_json.get("assets")?.as_array()?;
    let mut secondary: Option<(String, String)> = None;

    for a in assets {
        let name = a.get("name").and_then(Value::as_str).unwrap_or("").trim();
        let url = a
            .get("browser_download_url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if name.is_empty() || url.is_empty() {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".txt") || lower.ends_with(".sig") || lower.ends_with(".sha256") {
            continue;
        }
        let has_arm64 = lower.contains("arm64") || lower.contains("aarch64");
        let has_x64 = lower.contains("x64") || lower.contains("amd64") || lower.contains("x86_64");

        if is_portable {
            if !lower.ends_with(".zip") {
                continue;
            }
            let arch_ok = if is_arm64 { has_arm64 } else { !has_arm64 };
            if !arch_ok {
                continue;
            }
            if lower.contains("portable") && (is_arm64 || has_x64) {
                return Some((name.to_string(), url.to_string()));
            }
            if lower.contains("portable") && secondary.is_none() {
                secondary = Some((name.to_string(), url.to_string()));
            }
        } else {
            if !lower.ends_with(".exe") {
                continue;
            }
            let arch_ok = if is_arm64 {
                has_arm64 && !has_x64
            } else {
                !has_arm64
            };
            if !arch_ok {
                continue;
            }
            if lower.contains("setup") {
                return Some((name.to_string(), url.to_string()));
            }
            if secondary.is_none() {
                secondary = Some((name.to_string(), url.to_string()));
            }
        }
    }
    secondary
}

fn select_release_asset(release_json: &Value, is_portable: bool) -> Option<(String, String)> {
    select_release_asset_for_arch(release_json, is_portable, cfg!(target_arch = "aarch64"))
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

fn apply_rollout_selection_metadata(
    next: &mut UpdateStateSnapshot,
    sel: &ReleaseSelectionResult,
) {
    next.rollout_active = sel.rollout_active;
    next.rollout_percent = sel.rollout_percent;
    next.rollout_halted = sel.rollout_halted;
    if !sel.stable_tag.is_empty() {
        next.stable_latest_version = sel.stable_tag.clone();
        next.stable_release_url = if sel.stable_release_url.trim().is_empty() {
            format!(
                "https://github.com/yuan278501381/Tools3000/releases/tag/{}",
                sel.stable_tag
            )
        } else {
            sel.stable_release_url.clone()
        };
    }
}

fn record_update_error_timestamp(cfg: &ConfigStore) {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    if ts > 0 {
        let _ = cfg.set_value(t3k_update::constants::CFG_LAST_UPDATE_ERROR_UNIX, json!(ts));
    }
}

fn apply_manifest_signature_rejection(
    cfg: &ConfigStore,
    next: &mut UpdateStateSnapshot,
    fail_reason: &str,
) {
    clear_staged_installer_state(cfg);
    record_update_error_timestamp(cfg);
    next.status = "error".to_string();
    next.ready_to_install = false;
    next.error = "signatureInvalid".to_string();
    next.verification_detail = if fail_reason.trim().is_empty() {
        "ed25519_invalid".to_string()
    } else {
        fail_reason.trim().to_string()
    };
    next.manual_upgrade_recommended = true;
}

fn apply_trust_policy_rejection(
    cfg: &ConfigStore,
    next: &mut UpdateStateSnapshot,
    decision: &t3k_update::trust_policy::UpdateTrustDecision,
    sha_matched: bool,
) {
    clear_staged_installer_state(cfg);
    record_update_error_timestamp(cfg);
    let err_code = if !decision.error_code.is_empty() {
        decision.error_code.clone()
    } else if !sha_matched {
        "checksumMismatch".to_string()
    } else {
        "signatureInvalid".to_string()
    };
    next.status = "error".to_string();
    next.ready_to_install = false;
    next.error = err_code.clone();
    next.verification_detail = decision.detail.clone();
    next.manual_upgrade_recommended = err_code == "signatureInvalid";
}

impl UpdateCheckProvider for HttpUpdateCheckProvider {
    fn check(&self, force: bool, current: &UpdateStateSnapshot) -> UpdateStateSnapshot {
        let mut next = current.clone();
        let current_version = resolve_effective_current_version();
        next.current_version = current_version.clone();
        next.current_is_pre_release = is_strict_prerelease_semver(&current_version);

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

        let receive_beta = t3k_update::module::sync_update_channel_from_config(&self.config);
        let anonymous_ping = self.config.get_or("/general/anonymousUpdatePing", true);
        let auto_download = self.config.get_or("/general/autoDownloadUpdates", true);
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
                .and_then(|p| {
                    p.parent()
                        .map(|d| d.join("portable.flag").is_file() || d.join(".portable").is_file())
                })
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
            os_primary_lang: &ui_lang,
            receive_beta_updates: receive_beta,
        });

        let proxy_url = self
            .config
            .get_value("/network/proxyUrl")
            .and_then(|v| {
                v.as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            });
        let http_opts = HttpRequestOptions {
            timeout_ms: 8_000,
            max_response_bytes: 1024 * 1024,
            user_agent: Some("Tools3000/1.7 (UpdateChecker)".to_string()),
            proxy_url: proxy_url.clone(),
            ..Default::default()
        };

        let (origin, is_test_origin) = resolve_gateway_origin();
        let url = format!("{origin}{}", spec.query_path);
        let mut selected_ver_and_release: Option<(String, Value)> = None;
        let mut primary_err = String::new();

        match http_client::http_request_extended(
            "GET",
            &url,
            &[],
            None,
            &http_opts,
            true,
            &[
                "X-Tools3000-Utc-Buckets",
                "X-T3K-UTC-Buckets",
                "X-Tools3000-Region-Hint",
            ],
        ) {
            Ok(ext) if (200..300).contains(&ext.status_code) => {
                // 消费网关无状态区域提示（cn | global），使海外用户首轮零跨境直连 GitHub / 全球边缘，大陆直连秒命中 CNB
                if !is_test_origin
                    && let Some(hint) = ext
                        .headers
                        .get("x-tools3000-region-hint")
                        .or_else(|| ext.headers.get("X-Tools3000-Region-Hint"))
                        .map(|s| s.trim().to_ascii_lowercase())
                {
                    match hint.as_str() {
                        "cn" => set_session_preferred_region(MirrorRegion::China),
                        "global" => set_session_preferred_region(MirrorRegion::Global),
                        _ => {}
                    }
                }
                // 网关返回 2xx 后立即回写零 PII 盲分桶水位，防同日/同周/同月重复上报
                if anonymous_ping
                    && (spec.count_day
                        || spec.count_week
                        || spec.count_month
                        || spec.count_version_upgrade)
                {
                    let buckets_hdr = ext
                        .headers
                        .get("x-tools3000-utc-buckets")
                        .or_else(|| ext.headers.get("X-Tools3000-Utc-Buckets"))
                        .or_else(|| ext.headers.get("x-t3k-utc-buckets"))
                        .or_else(|| ext.headers.get("X-T3K-UTC-Buckets"))
                        .map(String::as_str);
                    persist_ping_watermarks(
                        &self.config,
                        &current_version,
                        &today,
                        buckets_hdr,
                        spec.count_day || spec.count_version_upgrade,
                        spec.count_week,
                        spec.count_month,
                    );
                }

                match String::from_utf8(ext.body) {
                    Ok(body_text) if validate_gateway_payload_json(&body_text) => {
                        if let Ok(doc) = serde_json::from_str::<Value>(&body_text) {
                            let (stable, rollout, beta, extra_halted) =
                                extract_gateway_policy_candidates(&doc);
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

                            apply_rollout_selection_metadata(&mut next, &sel);

                            if !current.latest_version.is_empty() {
                                let halt_dec = evaluate_halt_circuit_breaker(
                                    &current.latest_version,
                                    &sel.halted_tags,
                                    0,
                                    true,
                                );
                                if halt_dec.should_revoke_staged {
                                    if let Some(prev_staged) = self
                                        .config
                                        .get_value("/update/stagedInstallerPath")
                                        .and_then(|v| v.as_str().map(str::to_string))
                                        .filter(|s| !s.trim().is_empty())
                                    {
                                        let prev_path = PathBuf::from(&prev_staged);
                                        let updates_dir = self.data_dir.join("updates");
                                        if is_path_inside_updates_dir(&updates_dir, &prev_path) {
                                            let _ = std::fs::remove_file(&prev_path);
                                        }
                                    }
                                    clear_staged_installer_state(&self.config);
                                    next.has_update = false;
                                    next.status = "halted".to_string();
                                    next.ready_to_install = false;
                                    next.error = halt_dec.reason;
                                    return next;
                                }
                            }

                            if !sel.has_selection || sel.selected_tag.is_empty() {
                                next.has_update = false;
                                next.status = "upToDate".to_string();
                                next.ready_to_install = false;
                                return next;
                            }

                            let norm_tag = normalize_strict_release_tag(&sel.selected_tag);
                            let effective_ver = if norm_tag.is_empty() {
                                sel.selected_tag.clone()
                            } else {
                                norm_tag
                            };
                            if let Ok(rel_json) = serde_json::from_str::<Value>(&sel.selected_json) {
                                selected_ver_and_release = Some((effective_ver, rel_json));
                            } else {
                                selected_ver_and_release = Some((effective_ver, json!({})));
                            }
                        } else {
                            primary_err = "invalid gateway json".to_string();
                        }
                    }
                    Ok(_) => primary_err = "gateway_payload_validation_failed".to_string(),
                    Err(_) => primary_err = "invalid UTF-8 gateway payload".to_string(),
                }
            }
            Ok(ext) => {
                primary_err = format!("HTTP {}", ext.status_code);
            }
            Err(err) => {
                primary_err = err;
            }
        }

        // 1 级网关不可用时，非 loopback 测试源自动执行 2-3 级降级回退（GitHub API -> HTML 302 -> Scoop）
        if selected_ver_and_release.is_none() && !is_test_origin {
            t3k_warn!(
                "[WARN] 更新网关 1 级检测失败 ({})，启动 2-3 级降级回退",
                primary_err
            );
            if let Some((ver, rel_json, tier_name)) =
                fallback_fetch_release_tier2_tier3(receive_beta, &http_opts)
            {
                t3k_info!(
                    "[INFO] 更新检测经降级回退命中: tier={}, version={}",
                    tier_name,
                    ver
                );
                if next.stable_latest_version.is_empty()
                    && (!receive_beta || !is_strict_prerelease_semver(&ver))
                {
                    next.stable_latest_version = ver.clone();
                    next.stable_release_url = rel_json
                        .get("html_url")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .unwrap_or_else(|| {
                            format!("https://github.com/yuan278501381/Tools3000/releases/tag/{ver}")
                        });
                }
                selected_ver_and_release = Some((ver, rel_json));
            }
        }

        let Some((effective_ver, rel_json)) = selected_ver_and_release else {
            next.status = "error".to_string();
            next.ready_to_install = false;
            next.error = if primary_err.is_empty() {
                "update_check_failed".to_string()
            } else {
                primary_err
            };
            return next;
        };

        if !force
            && !dismissed.is_empty()
            && normalize_strict_release_tag(&dismissed) == effective_ver
        {
            next.has_update = false;
            next.status = "dismissed".to_string();
            next.ready_to_install = false;
            return next;
        }
        if !is_newer_strict_release_semver(&effective_ver, &current_version) {
            next.has_update = false;
            next.status = "upToDate".to_string();
            next.ready_to_install = false;
            return next;
        }

        next.has_update = true;
        next.latest_version = effective_ver;
        next.status = "available".to_string();
        next.ready_to_install = false;

        if let Some((asset_name, dl_url)) =
            select_release_asset(&rel_json, pkg_channel == "portable")
        {
            if let Some(html_url) = rel_json.get("html_url").and_then(Value::as_str) {
                next.release_url = html_url.to_string();
            }
            next.asset_name = asset_name.clone();
            next.download_url = dl_url.clone();
            let _ = self
                .config
                .set_value("/update/downloadUrl", json!(dl_url.clone()));

            if auto_download && is_trusted_release_download_url(&dl_url) {
                let updates_dir = self.data_dir.join("updates");
                let _ = std::fs::create_dir_all(&updates_dir);
                let dest = updates_dir.join(&asset_name);
                let part_path = updates_dir.join(format!("{asset_name}.part"));

                let sums_url = find_asset_url(&rel_json, "SHA256SUMS.txt");
                let sig_url = find_asset_url(&rel_json, "SHA256SUMS.txt.sig");
                if let (Some(su), Some(sigu)) = (sums_url, sig_url) {
                    let mirror_enabled = self.config.get_or("/general/updateMirrorEnabled", true);
                    let mut manifest_state = AuthoritativeManifestState::default();
                    fetch_authoritative_manifest_multi_source(
                        &su,
                        &sigu,
                        &asset_name,
                        mirror_enabled,
                        proxy_url.as_deref(),
                        &mut manifest_state,
                    );

                    if manifest_state.ed25519_sig_present && !manifest_state.ed25519_sig_valid {
                        t3k_warn!(
                            "[WARN] 更新清单 Ed25519 验签失败，拒绝自动下载版本 {}",
                            next.latest_version
                        );
                        apply_manifest_signature_rejection(
                            &self.config,
                            &mut next,
                            &manifest_state.ed25519_fail_reason,
                        );
                        return next;
                    }

                    let mirrors = build_update_download_mirrors(&dl_url, mirror_enabled);
                    let dl_opts = ResilientDownloadOptions {
                        user_agent: "Tools3000/1.7 (AutoUpdateDownloader)".to_string(),
                        proxy_url: proxy_url.clone(),
                        max_file_bytes: 512 * 1024 * 1024,
                        ..Default::default()
                    };
                    let cancel = DownloadCancelToken::new();
                    let dl_out =
                        download_to_part_file(&mirrors, &part_path, &dl_opts, Some(&cancel), |_| {});
                    if dl_out.success {
                        if needs_manifest_or_signature_fetch(&manifest_state) {
                            fetch_authoritative_manifest_multi_source(
                                &su,
                                &sigu,
                                &asset_name,
                                mirror_enabled,
                                proxy_url.as_deref(),
                                &mut manifest_state,
                            );
                        }
                        let actual_sha = compute_file_sha256_hex(&part_path).unwrap_or_default();
                        let sha_checked = !manifest_state.expected_sha256.is_empty();
                        let sha_matched = sha_checked
                            && manifest_state
                                .expected_sha256
                                .eq_ignore_ascii_case(&actual_sha);
                        let is_exe = asset_name.to_ascii_lowercase().ends_with(".exe");
                        let auth_insp = if is_exe {
                            crate::update_authenticode::inspect_authenticode_for_update_policy(
                                &part_path,
                                None,
                            )
                        } else {
                            crate::update_authenticode::AuthenticodePolicyInspection {
                                host_tier: HostAuthenticodeTier::Unsigned,
                                target_state: TargetAuthenticodeState::NotApplicable,
                                ..Default::default()
                            }
                        };
                        let decision = evaluate_update_trust_policy(&UpdateTrustPolicyInput {
                            is_exe,
                            require_signature: true,
                            sha256_checked: sha_checked,
                            sha256_matched: sha_matched,
                            ed25519_sig_present: manifest_state.ed25519_sig_present,
                            ed25519_sig_valid: manifest_state.ed25519_sig_valid,
                            ed25519_sig_fetch_transient_failure: manifest_state
                                .ed25519_sig_fetch_transient_failure,
                            ed25519_fail_reason: manifest_state.ed25519_fail_reason.clone(),
                            host_tier: auth_insp.host_tier,
                            target_auth_state: auth_insp.target_state,
                            target_auth_reason: auth_insp.reason,
                        });

                        let trust_ok = decision.allowed
                            && sha_matched
                            && (manifest_state.ed25519_sig_valid
                                || decision.trust_mode == "public_ca_only"
                                || decision.trust_mode == "matched_host_signer");
                        if trust_ok {
                            if atomic_move_part_to_dest(&part_path, &dest).is_ok() {
                                persist_staged_installer_state(
                                    &self.config,
                                    &dest,
                                    &actual_sha,
                                    &decision.trust_mode,
                                );
                                let _ = self.config.set_value("/update/latestVersion", json!(next.latest_version));
                                let _ = self.config.set_value("/update/releaseUrl", json!(next.release_url));
                                let _ = self.config.set_value("/update/assetName", json!(next.asset_name));
                                next.status = "readyToInstall".to_string();
                                next.ready_to_install = true;
                                next.progress = 100;
                                next.staged_installer_path = dest.display().to_string();
                                next.error.clear();
                                next.verification_detail = decision.trust_mode.clone();
                                next.manual_upgrade_recommended = false;
                                next.normalize_status();
                                t3k_info!(
                                    "[OK] 自动更新包断点续传并完成 Ed25519 + SHA-256 验签: version={}, file={}",
                                    next.latest_version,
                                    dest.display()
                                );
                            }
                        } else {
                            if !decision.preserve_downloaded_asset {
                                let _ = std::fs::remove_file(&part_path);
                            }
                            apply_trust_policy_rejection(&self.config, &mut next, &decision, sha_matched);
                        }
                    }
                } else {
                    t3k_warn!("[WARN] 更新发布缺少 SHA256SUMS.txt / .sig，跳过自动下载");
                }
            }
        }

        next.normalize_status();
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_update::ReleaseCandidateMeta;

    #[test]
    fn beta_to_stable_switch_preserves_stable_version_and_url_even_when_up_to_date() {
        let sel = evaluate_release_selection_policy(&ReleaseSelectionInput {
            current_version: "1.8.0-beta.2".to_string(),
            receive_beta_updates: false,
            is_manual_check: true,
            local_rollout_seed: "0123456789abcdef0123456789abcdef".to_string(),
            stable: ReleaseCandidateMeta {
                tag_name: "v1.7.26".to_string(),
                raw_json: r#"{"tag_name":"v1.7.26","html_url":"https://github.com/yuan278501381/Tools3000/releases/tag/v1.7.26"}"#.to_string(),
                release_url: "https://github.com/yuan278501381/Tools3000/releases/tag/v1.7.26".to_string(),
                is_prerelease: false,
                halted: false,
                halt_reason: String::new(),
                percent: 100,
            },
            rollout: ReleaseCandidateMeta::default(),
            beta: ReleaseCandidateMeta {
                tag_name: "v1.8.0-beta.2".to_string(),
                raw_json: r#"{"tag_name":"v1.8.0-beta.2","prerelease":true}"#.to_string(),
                release_url: "https://github.com/yuan278501381/Tools3000/releases/tag/v1.8.0-beta.2".to_string(),
                is_prerelease: true,
                halted: false,
                halt_reason: String::new(),
                percent: 100,
            },
            extra_halted_tags: Vec::new(),
        });

        let mut snap = UpdateStateSnapshot {
            current_version: "1.8.0-beta.2".to_string(),
            status: "upToDate".to_string(),
            has_update: false,
            ..Default::default()
        };
        apply_rollout_selection_metadata(&mut snap, &sel);
        snap.normalize_status();

        assert!(snap.current_is_pre_release);
        assert_eq!(snap.stable_latest_version, "v1.7.26");
        assert_eq!(
            snap.stable_release_url,
            "https://github.com/yuan278501381/Tools3000/releases/tag/v1.7.26"
        );
        let serialized = serde_json::to_value(&snap).expect("serialize");
        assert_eq!(serialized["currentIsPreRelease"], json!(true));
        assert_eq!(serialized["stableLatestVersion"], json!("v1.7.26"));
        assert_eq!(
            serialized["stableReleaseUrl"],
            json!("https://github.com/yuan278501381/Tools3000/releases/tag/v1.7.26")
        );
    }

    #[test]
    fn select_release_asset_matches_real_v1725_cloud_filenames_without_cross_mode_fallback() {
        let real_v1725 = json!({
            "tag_name": "v1.7.25",
            "assets": [
                {
                    "name": "SHA256SUMS.txt",
                    "browser_download_url": "https://github.com/yuan278501381/Tools3000/releases/download/v1.7.25/SHA256SUMS.txt"
                },
                {
                    "name": "SHA256SUMS.txt.sig",
                    "browser_download_url": "https://github.com/yuan278501381/Tools3000/releases/download/v1.7.25/SHA256SUMS.txt.sig"
                },
                {
                    "name": "Tools3000-v1.7.25-Setup.exe",
                    "browser_download_url": "https://github.com/yuan278501381/Tools3000/releases/download/v1.7.25/Tools3000-v1.7.25-Setup.exe"
                },
                {
                    "name": "Tools3000-v1.7.25-win-x64-portable.zip",
                    "browser_download_url": "https://github.com/yuan278501381/Tools3000/releases/download/v1.7.25/Tools3000-v1.7.25-win-x64-portable.zip"
                }
            ]
        });

        let (x64_setup_name, _) =
            select_release_asset_for_arch(&real_v1725, false, false).expect("x64 setup");
        assert_eq!(x64_setup_name, "Tools3000-v1.7.25-Setup.exe");

        let (x64_port_name, _) =
            select_release_asset_for_arch(&real_v1725, true, false).expect("x64 portable");
        assert_eq!(x64_port_name, "Tools3000-v1.7.25-win-x64-portable.zip");

        // ARM64 不得误选 x64 产物
        assert!(select_release_asset_for_arch(&real_v1725, false, true).is_none());
        assert!(select_release_asset_for_arch(&real_v1725, true, true).is_none());

        let with_arm64 = json!({
            "assets": [
                {
                    "name": "Tools3000-v1.7.26-Setup.exe",
                    "browser_download_url": "https://github.com/yuan278501381/Tools3000/releases/download/v1.7.26/Tools3000-v1.7.26-Setup.exe"
                },
                {
                    "name": "Tools3000-v1.7.26-Setup-arm64.exe",
                    "browser_download_url": "https://github.com/yuan278501381/Tools3000/releases/download/v1.7.26/Tools3000-v1.7.26-Setup-arm64.exe"
                },
                {
                    "name": "Tools3000-v1.7.26-win-arm64-portable.zip",
                    "browser_download_url": "https://github.com/yuan278501381/Tools3000/releases/download/v1.7.26/Tools3000-v1.7.26-win-arm64-portable.zip"
                }
            ]
        });
        assert_eq!(
            select_release_asset_for_arch(&with_arm64, false, false).unwrap().0,
            "Tools3000-v1.7.26-Setup.exe"
        );
        assert_eq!(
            select_release_asset_for_arch(&with_arm64, false, true).unwrap().0,
            "Tools3000-v1.7.26-Setup-arm64.exe"
        );
        assert_eq!(
            select_release_asset_for_arch(&with_arm64, true, true).unwrap().0,
            "Tools3000-v1.7.26-win-arm64-portable.zip"
        );

        let synth = synthesize_release_json_from_tag("v1.7.26").expect("synth");
        let (synth_setup, _) = select_release_asset(&synth, false).expect("synth setup");
        let (synth_port, _) = select_release_asset(&synth, true).expect("synth portable");
        if cfg!(target_arch = "aarch64") {
            assert_eq!(synth_setup, "Tools3000-v1.7.26-Setup-arm64.exe");
            assert_eq!(synth_port, "Tools3000-v1.7.26-win-arm64-portable.zip");
        } else {
            assert_eq!(synth_setup, "Tools3000-v1.7.26-Setup.exe");
            assert_eq!(synth_port, "Tools3000-v1.7.26-win-x64-portable.zip");
        }
    }

    #[test]
    fn ed25519_signature_failure_snapshot_aligns_status_error_and_verification_detail() {
        let mut snap = UpdateStateSnapshot {
            status: "error".to_string(),
            error: "signatureInvalid".to_string(),
            verification_detail: "ed25519_invalid".to_string(),
            ready_to_install: false,
            ..Default::default()
        };
        snap.normalize_status();
        let val = serde_json::to_value(&snap).unwrap();
        assert_eq!(val["status"], json!("error"));
        assert_eq!(val["error"], json!("signatureInvalid"));
        assert_eq!(val["verificationDetail"], json!("ed25519_invalid"));
        assert_eq!(val["manualUpgradeRecommended"], json!(true));
        assert_eq!(val["readyToInstall"], json!(false));

        let cfg = ConfigStore::new();
        cfg.set_value("/general/receiveBetaUpdates", json!(true)).unwrap();
        assert!(t3k_update::module::sync_update_channel_from_config(&cfg));
        assert_eq!(cfg.get_or("/update/channel", String::new()), "beta");
        cfg.set_value("/general/receiveBetaUpdates", json!(false)).unwrap();
        assert!(!t3k_update::module::sync_update_channel_from_config(&cfg));
        assert_eq!(cfg.get_or("/update/channel", String::new()), "stable");

        // Verify both automatic gateway rejection branches clear staged state and persist /update/lastErrorUnix > 0
        cfg.set_value("/update/stagedInstallerPath", json!("C:\\temp\\stale.exe")).unwrap();
        let mut sig_snap = UpdateStateSnapshot::default();
        apply_manifest_signature_rejection(&cfg, &mut sig_snap, "ed25519_invalid");
        assert_eq!(sig_snap.status, "error");
        assert_eq!(sig_snap.error, "signatureInvalid");
        assert_eq!(sig_snap.verification_detail, "ed25519_invalid");
        assert!(sig_snap.manual_upgrade_recommended);
        assert!(!sig_snap.ready_to_install);
        assert_eq!(cfg.get_or("/update/stagedInstallerPath", String::new()), "");
        assert!(
            cfg.get_value(t3k_update::constants::CFG_LAST_UPDATE_ERROR_UNIX)
                .and_then(|v| v.as_i64())
                .unwrap_or(0)
                > 0
        );

        let cfg2 = ConfigStore::new();
        let mut trust_snap = UpdateStateSnapshot::default();
        let trust_dec = t3k_update::trust_policy::UpdateTrustDecision {
            allowed: false,
            error_code: "signatureInvalid".to_string(),
            detail: "target_no_signature".to_string(),
            ..Default::default()
        };
        apply_trust_policy_rejection(&cfg2, &mut trust_snap, &trust_dec, true);
        assert_eq!(trust_snap.status, "error");
        assert_eq!(trust_snap.error, "signatureInvalid");
        assert_eq!(trust_snap.verification_detail, "target_no_signature");
        assert!(
            cfg2.get_value(t3k_update::constants::CFG_LAST_UPDATE_ERROR_UNIX)
                .and_then(|v| v.as_i64())
                .unwrap_or(0)
                > 0
        );
    }

    #[test]
    fn startup_pre_upgrade_cold_backup_triggers_for_cross_version_or_beta_and_is_idempotent() {
        assert!(should_create_pre_upgrade_backup("1.7.21", "9.9.0-beta.1"));
        assert!(should_create_pre_upgrade_backup("1.7.21", "1.7.22-beta.1"));
        assert!(should_create_pre_upgrade_backup("1.7.21", "1.8.0"));
        assert!(!should_create_pre_upgrade_backup("1.7.21", "1.7.22"));
        assert!(!should_create_pre_upgrade_backup("9.9.0-beta.1", "9.9.0-beta.1"));
        assert!(!should_create_pre_upgrade_backup("", "9.9.0-beta.1"));

        let tmp = std::env::temp_dir().join(format!(
            "t3k_pre_upgrade_backup_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("config")).unwrap();
        let cfg_file = tmp.join("config").join("config.json");
        std::fs::write(&cfg_file, r#"{"sentinel":"keep-me","app":{"lastSeenVersion":"1.7.21"}}"#)
            .unwrap();

        ensure_pre_upgrade_cold_backup_for_versions(&tmp, "1.7.21", "9.9.0-beta.1");
        let bdir = tmp
            .join("backups")
            .join("pre-upgrade-v1.7.21-to-v9.9.0-beta.1");
        let meta_file = bdir.join("backup_meta.json");
        let copied_cfg = bdir.join("config").join("config.json");
        assert!(meta_file.is_file());
        assert!(copied_cfg.is_file());
        let meta_json: Value =
            serde_json::from_str(&std::fs::read_to_string(&meta_file).unwrap()).unwrap();
        assert_eq!(meta_json["schemaVersion"], json!(1));
        assert_eq!(meta_json["previousVersion"], json!("1.7.21"));
        assert_eq!(meta_json["currentVersion"], json!("9.9.0-beta.1"));
        assert_eq!(meta_json["files"], json!(["config/config.json"]));

        // 二次启动必须幂等跳过（不覆写既有冷备份）
        std::fs::write(&cfg_file, r#"{"sentinel":"mutated-after-upgrade"}"#).unwrap();
        std::fs::write(&meta_file, r#"{"schemaVersion":1,"sentinel":"keep-existing-meta"}"#).unwrap();
        ensure_pre_upgrade_cold_backup_for_versions(&tmp, "1.7.21", "9.9.0-beta.1");
        assert!(
            std::fs::read_to_string(&copied_cfg)
                .unwrap()
                .contains("keep-me")
        );
        assert!(
            std::fs::read_to_string(&meta_file)
                .unwrap()
                .contains("keep-existing-meta")
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn stable_patch_only_or_same_version_skips_pre_upgrade_cold_backup() {
        let tmp = std::env::temp_dir().join(format!(
            "t3k_pre_upgrade_skip_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("config")).unwrap();
        std::fs::write(tmp.join("config").join("config.json"), r#"{"ok":true}"#).unwrap();

        ensure_pre_upgrade_cold_backup_for_versions(&tmp, "1.7.21", "1.7.22");
        ensure_pre_upgrade_cold_backup_for_versions(&tmp, "1.7.21", "1.7.21");
        assert!(!tmp.join("backups").exists());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
