//! 更新安全链、便携版 PowerShell 就地更新器、槽 4 `PrefInsightPolicy` 隐私预览与 StarPrompt 活跃度初始化 (`update_ops.rs`)。
//!
//! 1:1 对齐 `main:src/core/update/UpdateChecker.cpp` 与 `main:src/core/update/PrefInsightPolicy.h`。

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use t3k_config::ConfigStore;
use t3k_extension_sdk::RpcError;
use t3k_logging::t3k_info;
use t3k_system::fs_atomic::atomic_write_str;
use t3k_system::{ResourceProfileSnapshot, is_whitelisted_feature_usage_code};
use t3k_update::constants::{GATEWAY_ORIGIN, STEADY_STATE_MIN_AGE_SECS};
use t3k_update::trust_policy::{
    AuthoritativeManifestState, HostAuthenticodeTier, ManifestFetchStatus, TargetAuthenticodeState,
    UpdateTrustPolicyInput, classify_manifest_http_fetch, evaluate_update_trust_policy,
    needs_manifest_or_signature_fetch,
};
use t3k_update::{
    BUILTIN_MODULE_CATALOG_REV, EnvInsightSnapshot, ModInsightSnapshot,
    PrivacyPingPreviewContext, build_privacy_ping_preview,
    classify_disk_topology, classify_dpi_scale_bucket, classify_monitor_count_bucket,
    classify_ram_bucket, compute_file_sha256_hex, compute_reader_sha256_hex,
    compute_utc_calendar_buckets, evaluate_halt_circuit_breaker,
    extract_expected_sha256_for_asset, extract_gateway_policy_candidates,
    resolve_initial_first_seen_unix, validate_gateway_payload_json,
    verify_official_release_manifest,
};
#[cfg(any(test, feature = "test-hooks"))]
use t3k_update::{parse_strict_loopback_test_origin, verify_release_manifest_with_key};

use crate::composition::HostCompositionRoot;
use crate::http_client::{self, DownloadCancelToken};

use super::resilient_downloader::{
    MirrorEndpoint, MirrorRegion, ResilientDownloadOptions, atomic_move_part_to_dest,
    download_to_part_file, extract_url_host,
};
use super::check_airgap;

const GITHUB_RELEASE_DOWNLOAD_PREFIX: &str =
    "https://github.com/yuan278501381/tools3000/releases/download/";
const GITHUB_RELEASE_DOWNLOAD_CANONICAL_PREFIX: &str =
    "https://github.com/yuan278501381/Tools3000/releases/download/";
const OFFICIAL_R2_RELEASES_PREFIX: &str = "https://dl.tools3000.org/releases/";
const OFFICIAL_CNB_RELEASES_PREFIX: &str =
    "https://cnb.cool/yuan278501381/tools3000/-/releases/download/";
const OFFICIAL_CNB_RELEASES_CANONICAL_PREFIX: &str =
    "https://cnb.cool/yuan278501381/Tools3000/-/releases/download/";

const TRUSTED_DOWNLOAD_PREFIXES: &[&str] = &[
    GITHUB_RELEASE_DOWNLOAD_PREFIX,
    OFFICIAL_R2_RELEASES_PREFIX,
    OFFICIAL_CNB_RELEASES_PREFIX,
    "https://api.tools3000.org/",
    "https://ghfast.top/https://github.com/yuan278501381/tools3000/releases/download/",
];

const ALLOWED_PREF_TOP20_REGIONS: &[&str] = &[
    "cn", "us", "tw", "hk", "jp", "kr", "de", "fr", "gb", "ru", "br", "es", "it", "pl", "tr", "vn",
    "id", "in", "ca", "au",
];

fn unix_now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 严格校验更新下载 URL 是否属于官方发布资产、内置镜像或经环境变量授权的 loopback 测试源。
pub(crate) fn is_trusted_release_download_url(raw_url: &str) -> bool {
    let trimmed = raw_url.trim();
    if trimmed.is_empty()
        || trimmed.contains(['\r', '\n', ' ', '"', '\'', '@', '\\'])
        || trimmed.contains("..")
    {
        return false;
    }
    let low = trimmed.to_ascii_lowercase();
    #[cfg(any(test, feature = "test-hooks"))]
    let is_test_origin = std::env::var_os("TOOLS3000_UPDATE_GATEWAY_URL")
        .and_then(|s| s.into_string().ok())
        .and_then(|s| parse_strict_loopback_test_origin(s.trim()))
        .is_some_and(|(_, _, valid_origin)| {
            let origin_low = valid_origin.to_ascii_lowercase();
            low.starts_with(&format!("{origin_low}/")) || low == origin_low
        });
    #[cfg(not(any(test, feature = "test-hooks")))]
    let is_test_origin = false;

    TRUSTED_DOWNLOAD_PREFIXES
        .iter()
        .any(|prefix| low.starts_with(prefix))
        || is_test_origin
}

/// 提取官方 GitHub / `dl.tools3000.org` / `cnb.cool` 发布 URL 中的严格两段相对路径 `<tag>/<filename>`。
pub(crate) fn extract_official_release_rel_path(raw_url: &str) -> Option<&str> {
    let trimmed = raw_url.trim().split(['?', '#']).next().unwrap_or("").trim();
    if trimmed.is_empty()
        || trimmed.contains(['\r', '\n', ' ', '"', '\'', '@', '\\'])
        || trimmed.contains("..")
    {
        return None;
    }
    let low = trimmed.to_ascii_lowercase();
    let suffix = if low.starts_with(GITHUB_RELEASE_DOWNLOAD_PREFIX) {
        &trimmed[GITHUB_RELEASE_DOWNLOAD_PREFIX.len()..]
    } else if low.starts_with(OFFICIAL_R2_RELEASES_PREFIX) {
        &trimmed[OFFICIAL_R2_RELEASES_PREFIX.len()..]
    } else if low.starts_with(OFFICIAL_CNB_RELEASES_PREFIX) {
        &trimmed[OFFICIAL_CNB_RELEASES_PREFIX.len()..]
    } else {
        return None;
    };
    let (tag, file) = suffix.split_once('/')?;
    if tag.is_empty() || file.is_empty() || file.contains('/') {
        return None;
    }
    Some(suffix)
}

/// 按区域偏好为官方 GitHub / `dl.tools3000.org` / `cnb.cool` Release URL 生成双区域多活候选镜像列表。
///
/// - 全球非大陆 (`Global`)：`github.com` -> `dl.tools3000.org`（全球边缘 Anycast），正常情况 0 字节触碰 CNB；
/// - 中国大陆直连 (`China`)：`cnb.cool`（腾讯国内节点）-> `dl.tools3000.org` -> `ghfast.top` -> `github.com`；
/// - 无区域提示 (`Auto`)：默认全球优先，由 `ResilientModelDownloader` 3s Happy Eyeballs 并发轻探针自动择优。
pub(crate) fn build_update_download_mirrors_for_region(
    primary_url: &str,
    mirror_enabled: bool,
    preferred_region: MirrorRegion,
) -> Vec<MirrorEndpoint> {
    let mut out = Vec::new();
    let trimmed = primary_url.trim();
    if trimmed.is_empty() {
        return out;
    }
    if let Some(rel_suffix) = extract_official_release_rel_path(trimmed) {
        let github_url = format!("{GITHUB_RELEASE_DOWNLOAD_CANONICAL_PREFIX}{rel_suffix}");
        if !mirror_enabled {
            out.push(MirrorEndpoint::new(
                github_url,
                MirrorRegion::Global,
                "github-direct",
            ));
            return out;
        }
        let cnb_url = format!("{OFFICIAL_CNB_RELEASES_CANONICAL_PREFIX}{rel_suffix}");
        let r2_url = format!("{OFFICIAL_R2_RELEASES_PREFIX}{rel_suffix}");
        let ghfast_url = format!("https://ghfast.top/{github_url}");

        if preferred_region == MirrorRegion::China {
            out.push(MirrorEndpoint::new(
                cnb_url,
                MirrorRegion::China,
                "cnb-china-mirror",
            ));
            out.push(MirrorEndpoint::new(
                r2_url,
                MirrorRegion::China,
                "dl-tools3000-r2",
            ));
            out.push(MirrorEndpoint::new(
                ghfast_url,
                MirrorRegion::China,
                "ghfast-mirror",
            ));
            out.push(MirrorEndpoint::new(
                github_url,
                MirrorRegion::Global,
                "github-direct",
            ));
        } else {
            // Global / Auto：全球优先 GitHub + 全球边缘 Anycast，中国大陆镜像仅作跨区竞速或全挂兜底
            out.push(MirrorEndpoint::new(
                github_url,
                MirrorRegion::Global,
                "github-direct",
            ));
            out.push(MirrorEndpoint::new(
                r2_url,
                MirrorRegion::Global,
                "dl-tools3000-r2",
            ));
            out.push(MirrorEndpoint::new(
                cnb_url,
                MirrorRegion::China,
                "cnb-china-mirror",
            ));
            out.push(MirrorEndpoint::new(
                ghfast_url,
                MirrorRegion::China,
                "ghfast-mirror",
            ));
        }
        return out;
    }
    out.push(MirrorEndpoint::new(
        trimmed.to_string(),
        MirrorRegion::Auto,
        "primary",
    ));
    out
}

/// 按当前会话已探测/网关提示的区域偏好生成多活镜像列表。
pub(crate) fn build_update_download_mirrors(
    primary_url: &str,
    mirror_enabled: bool,
) -> Vec<MirrorEndpoint> {
    let preferred = super::resilient_downloader::session_preferred_region();
    build_update_download_mirrors_for_region(primary_url, mirror_enabled, preferred)
}

/// 构造 `SHA256SUMS.txt` 与 `SHA256SUMS.txt.sig` 的多源零信任拉取候选对（任意源取回均强制 Ed25519 本地验真）。
/// - 仅在明确命中 `MirrorRegion::China` 时优先 `cnb.cool`；
/// - `Global` 与未判定 `Auto` 始终优先 `github.com` -> `dl.tools3000.org`（全球边缘），杜绝海外用户首轮跨境绕路。
pub(crate) fn build_manifest_source_pairs(
    sums_url: &str,
    sig_url: &str,
    mirror_enabled: bool,
    preferred_region: MirrorRegion,
) -> Vec<(String, String, bool)> {
    let Some(sums_rel) = extract_official_release_rel_path(sums_url) else {
        return vec![(sums_url.trim().to_string(), sig_url.trim().to_string(), false)];
    };
    let Some((tag, _)) = sums_rel.split_once('/') else {
        return vec![(sums_url.trim().to_string(), sig_url.trim().to_string(), false)];
    };
    let gh_pair = (
        format!("{GITHUB_RELEASE_DOWNLOAD_CANONICAL_PREFIX}{tag}/SHA256SUMS.txt"),
        format!("{GITHUB_RELEASE_DOWNLOAD_CANONICAL_PREFIX}{tag}/SHA256SUMS.txt.sig"),
        false,
    );
    if !mirror_enabled {
        return vec![gh_pair];
    }
    let cnb_pair = (
        format!("{OFFICIAL_CNB_RELEASES_CANONICAL_PREFIX}{tag}/SHA256SUMS.txt"),
        format!("{OFFICIAL_CNB_RELEASES_CANONICAL_PREFIX}{tag}/SHA256SUMS.txt.sig"),
        true,
    );
    let r2_pair = (
        format!("{OFFICIAL_R2_RELEASES_PREFIX}{tag}/SHA256SUMS.txt"),
        format!("{OFFICIAL_R2_RELEASES_PREFIX}{tag}/SHA256SUMS.txt.sig"),
        true,
    );
    if preferred_region == MirrorRegion::China {
        vec![cnb_pair, r2_pair, gh_pair]
    } else {
        vec![gh_pair, r2_pair, cnb_pair]
    }
}

/// 推导同批次发布清单 (`SHA256SUMS.txt`) 与签名 (`SHA256SUMS.txt.sig`) URL。
fn derive_release_manifest_urls(download_url: &str) -> Option<(String, String)> {
    let clean = download_url.split('?').next().unwrap_or(download_url).trim();
    let slash_idx = clean.rfind('/')?;
    let base = &clean[..=slash_idx];
    if base.is_empty() {
        return None;
    }
    Some((
        format!("{base}SHA256SUMS.txt"),
        format!("{base}SHA256SUMS.txt.sig"),
    ))
}

fn verify_manifest_ed25519(manifest_bytes: &[u8], sig_text: &str) -> Result<String, String> {
    #[cfg(any(test, feature = "test-hooks"))]
    {
        let test_pub_hex = std::env::var_os("TOOLS3000_TEST_ED25519_PUBKEY_HEX")
            .and_then(|s| s.into_string().ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if let Some(ref pub_hex) = test_pub_hex {
            return verify_release_manifest_with_key(manifest_bytes, sig_text, "", pub_hex)
                .map(|_| "test-key".to_string())
                .map_err(str::to_string);
        }
    }
    verify_official_release_manifest(manifest_bytes, sig_text).map_err(str::to_string)
}

/// 单一事实源：按区域竞速结果多源拉取 `SHA256SUMS.txt` + `.sig` 并用硬编码官方 Ed25519 公钥本地零信任验真。
///
/// - 彻底消除被墙 GitHub 24s 头阻塞（CN 优先 `cnb.cool` -> `dl.tools3000.org` -> `github.com`）；
/// - 任何非官方镜像若返回篡改或失效 `.sig`，绝不直接判死刑，继续回退尝试其余源；
/// - 严格守住 `#420` 瞬态超时语义：仅当全部已探测源明确返回 404/410 时才置 `ed25519_sig_not_found = true`。
pub(crate) fn fetch_authoritative_manifest_multi_source(
    sums_url: &str,
    sig_url: &str,
    asset_name: &str,
    mirror_enabled: bool,
    proxy_url: Option<&str>,
    state: &mut AuthoritativeManifestState,
) {
    let preferred_region = super::resilient_downloader::session_preferred_region();
    let pairs = build_manifest_source_pairs(sums_url, sig_url, mirror_enabled, preferred_region);
    let req_opts = http_client::HttpRequestOptions {
        timeout_ms: 4_500,
        user_agent: Some("Tools3000/1.7 (UpdateManifest)".to_string()),
        proxy_url: proxy_url.map(str::to_string),
        max_response_bytes: 1024 * 1024,
        ..Default::default()
    };

    let mut any_sig_attempted = false;
    let mut all_sig_confirmed_not_found = true;
    let mut saw_sig_transient_error = false;
    let mut last_invalid_sig: Option<(String, String)> = None;

    for (cand_sums, cand_sig, is_mirror) in pairs {
        if !state.expected_sha256.is_empty() && state.ed25519_sig_valid {
            return;
        }

        // 若尚未拿到清单文本，尝试从当前源拉取 SHA256SUMS.txt
        let mut local_sums_body = if state.expected_sha256.is_empty() {
            None
        } else {
            Some(state.sums_body.clone())
        };
        let mut local_expected_sha = if state.expected_sha256.is_empty() {
            None
        } else {
            Some(state.expected_sha256.clone())
        };

        if local_expected_sha.is_none()
            && is_trusted_release_download_url(&cand_sums)
            && let Ok(r) = http_client::http_request_with_options(
                "GET",
                &cand_sums,
                &[],
                None,
                &req_opts,
            )
            && (200..300).contains(&r.status_code)
            && !http_client::is_html_content_type(&r.content_type)
            && let Ok(txt) = String::from_utf8(r.body)
            && let Some(sha) = extract_expected_sha256_for_asset(&txt, asset_name)
        {
            local_sums_body = Some(txt);
            local_expected_sha = Some(sha);
        }

        let (Some(sums_body), Some(expected_sha)) = (local_sums_body, local_expected_sha) else {
            continue;
        };

        // 官方源拉到的清单可直接锚定 SHA-256；镜像源清单需配合有效 Ed25519 签名才可无条件采信
        if !is_mirror && state.expected_sha256.is_empty() {
            state.sums_body = sums_body.clone();
            state.expected_sha256 = expected_sha.clone();
        }

        if state.ed25519_sig_valid {
            return;
        }
        if !is_trusted_release_download_url(&cand_sig) {
            continue;
        }

        any_sig_attempted = true;
        let sig_opts = http_client::HttpRequestOptions {
            max_response_bytes: 64 * 1024,
            ..req_opts.clone()
        };
        match http_client::http_request_with_options("GET", &cand_sig, &[], None, &sig_opts) {
            Ok(r) => {
                let effective_status = if http_client::is_html_content_type(&r.content_type)
                    && (200..300).contains(&r.status_code)
                {
                    502
                } else {
                    u32::from(r.status_code)
                };
                match classify_manifest_http_fetch(true, effective_status) {
                    ManifestFetchStatus::Ok => {
                        if let Ok(sig_txt) = String::from_utf8(r.body)
                            && !sig_txt.trim().is_empty()
                        {
                            match verify_manifest_ed25519(sums_body.as_bytes(), &sig_txt) {
                                Ok(kid) => {
                                    state.sums_body = sums_body;
                                    state.expected_sha256 = expected_sha;
                                    state.sig_body = sig_txt;
                                    state.ed25519_sig_present = true;
                                    state.ed25519_sig_valid = true;
                                    state.ed25519_sig_not_found = false;
                                    state.ed25519_sig_fetch_transient_failure = false;
                                    state.ed25519_key_id = kid;
                                    state.ed25519_fail_reason.clear();
                                    return;
                                }
                                Err(err) => {
                                    all_sig_confirmed_not_found = false;
                                    last_invalid_sig = Some((sig_txt, err));
                                    if !is_mirror {
                                        // 官方源直接返回坏签名：立即记录终止，防继续误采信
                                        break;
                                    }
                                    // 镜像源签名异常/过期：继续回退尝试下一个源（含 GitHub 官方源）
                                }
                            }
                        } else {
                            all_sig_confirmed_not_found = false;
                            saw_sig_transient_error = true;
                        }
                    }
                    ManifestFetchStatus::NotFound => {}
                    ManifestFetchStatus::TransientError => {
                        all_sig_confirmed_not_found = false;
                        saw_sig_transient_error = true;
                    }
                }
            }
            Err(_) => {
                all_sig_confirmed_not_found = false;
                saw_sig_transient_error = true;
            }
        }
    }

    if !state.ed25519_sig_valid {
        if let Some((sig_txt, err)) = last_invalid_sig {
            state.sig_body = sig_txt;
            state.ed25519_sig_present = true;
            state.ed25519_sig_valid = false;
            state.ed25519_sig_fetch_transient_failure = false;
            state.ed25519_fail_reason = err;
        } else if any_sig_attempted {
            if all_sig_confirmed_not_found && !saw_sig_transient_error {
                state.ed25519_sig_not_found = true;
                state.ed25519_sig_fetch_transient_failure = false;
            } else if saw_sig_transient_error {
                state.ed25519_sig_fetch_transient_failure = true;
            }
        }
    }
}

/// 持久化已验签落盘安装包的路径、SHA-256 摘要与信任模式。
pub(crate) fn persist_staged_installer_state(
    cfg: &ConfigStore,
    staged_path: &Path,
    sha256_hex: &str,
    trust_mode: &str,
) {
    let _ = cfg.set_value(
        "/update/stagedInstallerPath",
        json!(staged_path.display().to_string()),
    );
    let _ = cfg.set_value(
        "/update/stagedInstallerSha256",
        json!(sha256_hex.trim().to_ascii_lowercase()),
    );
    let _ = cfg.set_value("/update/stagedInstallerTrustMode", json!(trust_mode));
}

/// 清理已落盘更新包配置状态（`halted` 撤回或校验失败时同步清空防残留）。
pub(crate) fn clear_staged_installer_state(cfg: &ConfigStore) {
    let _ = cfg.set_value("/update/stagedInstallerPath", json!(""));
    let _ = cfg.set_value("/update/stagedInstallerSha256", json!(""));
    let _ = cfg.set_value("/update/stagedInstallerTrustMode", json!(""));
}

/// 以禁写禁删共享模式 (`FILE_SHARE_READ`) 打开待安装更新包，防止验证后至启动前被替换（TOCTOU）。
pub(crate) fn open_staged_installer_read_locked(path: &Path) -> std::io::Result<fs::File> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 0x0000_0001;
        fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(path)
    }
    #[cfg(not(windows))]
    {
        fs::OpenOptions::new().read(true).open(path)
    }
}

/// 抗 TOCTOU 锁定并复核待安装更新包的 SHA-256 与（针对 `.exe` 的）Authenticode 策略。
pub(crate) fn verify_and_lock_staged_installer(
    staged_path: &Path,
    expected_sha256: &str,
    trust_mode: &str,
    is_zip: bool,
    reference_host_path: Option<&Path>,
) -> Result<fs::File, String> {
    let exp = expected_sha256.trim().to_ascii_lowercase();
    if exp.len() != 64 || !exp.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("missing_or_invalid_staged_sha256".to_string());
    }
    let mut locked_file = open_staged_installer_read_locked(staged_path)
        .map_err(|e| format!("lock_staged_installer_failed: {e}"))?;
    let actual_sha = compute_reader_sha256_hex(&mut locked_file)
        .map_err(|e| format!("hash_staged_installer_failed: {e}"))?;
    if !actual_sha.eq_ignore_ascii_case(&exp) {
        return Err("staged_installer_sha256_mismatch".to_string());
    }

    if !is_zip {
        let auth_insp = crate::update_authenticode::inspect_authenticode_for_update_policy(
            staged_path,
            reference_host_path,
        );
        if auth_insp.target_state == TargetAuthenticodeState::TamperedOrInvalid {
            return Err(if auth_insp.reason.is_empty() {
                "target_signature_invalid".to_string()
            } else {
                auth_insp.reason
            });
        }
        if auth_insp.host_tier == HostAuthenticodeTier::PublicCaTrusted
            && auth_insp.target_state != TargetAuthenticodeState::PublicCaTrusted
        {
            return Err("host_trusted_downgrade_blocked".to_string());
        }
        match trust_mode.trim() {
            "public_ca_only" | "public_ca_and_ed25519"
                if auth_insp.target_state != TargetAuthenticodeState::PublicCaTrusted =>
            {
                return Err(if auth_insp.reason.is_empty() {
                    "target_publisher_mismatch".to_string()
                } else {
                    auth_insp.reason
                });
            }
            "matched_host_signer"
                if auth_insp.target_state != TargetAuthenticodeState::SelfSignedMatchedHost =>
            {
                return Err(if auth_insp.reason.is_empty() {
                    "signer_mismatch".to_string()
                } else {
                    auth_insp.reason
                });
            }
            _ => {}
        }
    }

    Ok(locked_file)
}

/// 严格校验目标路径必须位于 `updates_dir` 目录内，彻底杜绝目录穿越与任意文件执行。
pub(crate) fn is_path_inside_updates_dir(updates_dir: &Path, candidate: &Path) -> bool {
    let Ok(canon_dir) = fs::canonicalize(updates_dir) else {
        return false;
    };
    let Ok(canon_file) = fs::canonicalize(candidate) else {
        return false;
    };
    canon_file.is_file() && canon_file.starts_with(&canon_dir)
}

/// 1:1 复刻 `main:UpdateChecker.cpp:buildInstallerParametersForDir`（严禁 `/CLOSEAPPLICATIONS`）。
pub(crate) fn build_installer_parameters_for_dir(install_dir: &Path) -> String {
    let mut params = "/SILENT /NOCLOSEAPPLICATIONS /NORESTARTAPPLICATIONS /AUTOUPDATE".to_string();
    let mut dir_str = install_dir.display().to_string();
    while dir_str.len() > 3 && (dir_str.ends_with('\\') || dir_str.ends_with('/')) {
        dir_str.pop();
    }
    let sanitized: String = dir_str
        .chars()
        .filter(|&c| c != '"' && c != '\r' && c != '\n')
        .collect();
    if !sanitized.is_empty() {
        params.push_str(&format!(" /DIR=\"{sanitized}\""));
    }
    params
}

fn escape_ps_single_quoted(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\0' | '\r' | '\n' => continue,
            '\'' => out.push_str("''"),
            // PowerShell 将 U+2018..U+201B 弯单引号也视为单引号定界符，必须同等双写防注入
            '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' => {
                out.push(ch);
                out.push(ch);
            }
            other => out.push(other),
        }
    }
    out
}

/// 解析固定绝对路径 `%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe`（禁止相对 PATH 劫持）。
pub(crate) fn resolve_system_powershell_exe() -> Result<PathBuf, String> {
    let sys_root = std::env::var_os("SystemRoot")
        .or_else(|| std::env::var_os("WINDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    if !sys_root.is_absolute() {
        return Err(format!("invalid SystemRoot path: {}", sys_root.display()));
    }
    let ps = sys_root
        .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe");
    if !ps.is_file() {
        return Err(format!("system powershell.exe missing at {}", ps.display()));
    }
    Ok(ps)
}

/// 解析私有更新脚本目录（统一复用 `data_dir/updates` SSOT，严禁绕过便携路径契约落入 `%TEMP%` 或裸拼 `LOCALAPPDATA`）。
pub(crate) fn resolve_private_updates_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("updates")
}

/// 使用 CSPRNG 随机文件名 + `CREATE_NEW` 在私有更新目录独占创建 `.ps1` 文件（防抢占与 symlink 投毒）。
pub(crate) fn create_private_updater_script_file(
    updates_dir: &Path,
    script_body: &str,
) -> Result<PathBuf, String> {
    t3k_system::fs_atomic::ensure_directory_safe_no_reparse(updates_dir)
        .map_err(|e| format!("prepare private updates dir failed: {e}"))?;
    for _ in 0..8 {
        let rand_hex = t3k_backup::crypto::generate_random_hex_128()
            .unwrap_or_else(|_| format!("{:08x}{:016x}", std::process::id(), unix_now_secs()));
        let candidate = updates_dir.join(format!("t3k_portable_upd_{rand_hex}.ps1"));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(mut f) => {
                f.write_all(script_body.as_bytes())
                    .map_err(|e| format!("write private updater script failed: {e}"))?;
                f.sync_all()
                    .map_err(|e| format!("sync private updater script failed: {e}"))?;
                return Ok(candidate);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("create private updater script failed: {e}")),
        }
    }
    Err("exhausted unique script filename attempts".to_string())
}

/// 将 PowerShell 命令编码为 UTF-16LE Base64，供 `-EncodedCommand` 无引号注入传递。
pub(crate) fn encode_powershell_utf16le_base64(command: &str) -> String {
    let mut bytes = Vec::with_capacity(command.len() * 2);
    for unit in command.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    t3k_system::dpapi::encode_base64(&bytes)
}

/// 1:1 复刻 `main:UpdateChecker.cpp:2498-2943` 便携版事务型 PowerShell 就地更新脚本（零路径硬插值，优先绑定环境变量）。
pub(crate) fn build_portable_updater_script(
    zip_path: &Path,
    target_dir: &Path,
    log_path: &Path,
    parent_pid: u32,
    relaunch_after_update: bool,
) -> String {
    let zip_esc = escape_ps_single_quoted(&zip_path.display().to_string());
    let target_esc = escape_ps_single_quoted(&target_dir.display().to_string());
    let log_esc = escape_ps_single_quoted(&log_path.display().to_string());
    let relaunch_lit = if relaunch_after_update { "$true" } else { "$false" };

    format!(
        r#"$ErrorActionPreference = 'Stop'
$zipPath = if ($env:T3K_UPD_ZIP) {{ $env:T3K_UPD_ZIP }} else {{ '{zip_esc}' }}
$targetDir = if ($env:T3K_UPD_TARGET) {{ $env:T3K_UPD_TARGET }} else {{ '{target_esc}' }}
$logPath = if ($env:T3K_UPD_LOG) {{ $env:T3K_UPD_LOG }} else {{ '{log_esc}' }}
$parentPid = if ($env:T3K_UPD_PARENT_PID) {{ [int]$env:T3K_UPD_PARENT_PID }} else {{ {parent_pid} }}
$relaunch = if ($env:T3K_UPD_RELAUNCH) {{ $env:T3K_UPD_RELAUNCH -eq '1' }} else {{ {relaunch_lit} }}

function Write-UpdLog([string]$msg) {{
    try {{
        $ts = (Get-Date).ToString('yyyy-MM-dd HH:mm:ss.fff')
        $dir = Split-Path -Parent $logPath
        if ($dir -and -not (Test-Path -LiteralPath $dir)) {{
            New-Item -ItemType Directory -Path $dir -Force | Out-Null
        }}
        Add-Content -LiteralPath $logPath -Value "[$ts] $msg" -Encoding UTF8
    }} catch {{}}
}}

$protectedTopDirs = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
foreach ($d in @('.tools3000', 'data', 'portable_data', 'config', 'logs', 'screenshots', 'recordings', 'clipboard', 'updates')) {{
    [void]$protectedTopDirs.Add($d)
}}
$protectedTopFiles = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
foreach ($pf in @('portable.flag', 'unins000.exe', 'unins000.dat')) {{
    [void]$protectedTopFiles.Add($pf)
}}
function Test-IsProtectedTopEntry([string]$entryName, [bool]$isDir) {{
    if ([string]::IsNullOrWhiteSpace($entryName)) {{ return $true }}
    if ($entryName.StartsWith('.update_backup_', [System.StringComparison]::OrdinalIgnoreCase)) {{ return $true }}
    if ($isDir) {{ return $protectedTopDirs.Contains($entryName) }}
    return $protectedTopFiles.Contains($entryName)
}}

function Get-ProcessesInTargetDir([string]$normTarget, [string[]]$names) {{
    $matched = @{{}}
    foreach ($name in $names) {{
        foreach ($p in @(Get-Process -Name $name -ErrorAction SilentlyContinue)) {{
            try {{
                $modPath = $p.MainModule.FileName
                if ($modPath -and $modPath.StartsWith($normTarget, [System.StringComparison]::OrdinalIgnoreCase)) {{
                    $matched[$p.Id] = $p
                }}
            }} catch {{}}
        }}
    }}
    return @($matched.Values)
}}

$stageDir = Join-Path ([System.IO.Path]::GetTempPath()) ("Tools3000_PortableStage_" + $PID + "_" + [DateTime]::UtcNow.Ticks)
$backupName = ".update_backup_" + [DateTime]::UtcNow.ToString("yyyyMMddHHmmss") + "_" + $PID
$backupDir = Join-Path $targetDir $backupName
$backupCreated = $false
$committed = $false

try {{
    Write-UpdLog "[INFO] Portable transactional update started: zip=$zipPath target=$targetDir parentPid=$parentPid"
    if (-not (Test-Path -LiteralPath $zipPath -PathType Leaf)) {{ throw "Portable ZIP not found: $zipPath" }}
    if (-not (Test-Path -LiteralPath $targetDir -PathType Container)) {{ throw "Target directory not found: $targetDir" }}
    $normTarget = [System.IO.Path]::GetFullPath($targetDir).TrimEnd('\') + '\'

    if ($parentPid -gt 0) {{
        $deadline = [DateTime]::UtcNow.AddSeconds(15)
        while ([DateTime]::UtcNow -lt $deadline) {{
            if (-not (Get-Process -Id $parentPid -ErrorAction SilentlyContinue)) {{ break }}
            Start-Sleep -Milliseconds 150
        }}
        $stillParent = Get-Process -Id $parentPid -ErrorAction SilentlyContinue
        if ($stillParent) {{
            Write-UpdLog "[WARN] Force stopping parent pid=$parentPid"
            Stop-Process -Id $parentPid -Force -ErrorAction SilentlyContinue
        }}
    }}

    $companionNames = @('Tools3000', 'Tools3000_GpuiHost', 'Tools3000_Overlay', 'Tools3000_Worker', 'Tools3000_Service', 'Tools3000_Picasa_Viewer', 'Tools3000_ClipboardUI')
    $inDirProcs = Get-ProcessesInTargetDir $normTarget $companionNames
    if ($inDirProcs.Count -gt 0) {{
        foreach ($p in $inDirProcs) {{ try {{ [void]$p.CloseMainWindow() }} catch {{}} }}
        $grace = [DateTime]::UtcNow.AddMilliseconds(2500)
        while ([DateTime]::UtcNow -lt $grace) {{
            if ((Get-ProcessesInTargetDir $normTarget $companionNames).Count -eq 0) {{ break }}
            Start-Sleep -Milliseconds 150
        }}
        foreach ($p in (Get-ProcessesInTargetDir $normTarget $companionNames)) {{
            Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
        }}
    }}

    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [System.IO.Compression.ZipFile]::ExtractToDirectory($zipPath, $stageDir)
    $payloadRoot = $stageDir
    if (-not (Test-Path -LiteralPath (Join-Path $payloadRoot 'Tools3000.exe') -PathType Leaf)) {{
        $subDirs = @(Get-ChildItem -LiteralPath $stageDir -Directory)
        if ($subDirs.Count -eq 1 -and (Test-Path -LiteralPath (Join-Path $subDirs[0].FullName 'Tools3000.exe') -PathType Leaf)) {{
            $payloadRoot = $subDirs[0].FullName
        }}
    }}
    $stagedExePath = Join-Path $payloadRoot 'Tools3000.exe'
    if (-not (Test-Path -LiteralPath $stagedExePath -PathType Leaf) -or (Get-Item -LiteralPath $stagedExePath).Length -le 0) {{
        throw "Invalid portable package: Tools3000.exe missing in archive"
    }}

    $rootFull = [System.IO.Path]::GetFullPath($payloadRoot).TrimEnd('\') + '\'
    $payloadFiles = @()
    foreach ($f in @(Get-ChildItem -LiteralPath $payloadRoot -Recurse -File)) {{
        $rel = $f.FullName.Substring($rootFull.Length)
        $firstSeg = ($rel -split '[\\/]')[0]
        if (Test-IsProtectedTopEntry $firstSeg $true) {{ continue }}
        if (Test-IsProtectedTopEntry $firstSeg $false) {{ continue }}
        $payloadFiles += $f
    }}
    if ($payloadFiles.Count -eq 0) {{ throw "Invalid portable package: no deployable files" }}

    New-Item -ItemType Directory -Path $backupDir -Force | Out-Null
    $backupCreated = $true
    foreach ($item in @(Get-ChildItem -LiteralPath $targetDir -Force)) {{
        if (Test-IsProtectedTopEntry $item.Name $item.PSIsContainer) {{ continue }}
        $backupDest = Join-Path $backupDir $item.Name
        for ($attempt = 1; $attempt -le 8; $attempt++) {{
            try {{ Move-Item -LiteralPath $item.FullName -Destination $backupDest -Force; break }}
            catch {{ if ($attempt -eq 8) {{ throw }}; Start-Sleep -Milliseconds 300 }}
        }}
    }}

    $copiedCount = 0
    foreach ($f in $payloadFiles) {{
        $rel = $f.FullName.Substring($rootFull.Length)
        $dst = Join-Path $targetDir $rel
        $dstParent = Split-Path -Parent $dst
        if ($dstParent -and -not (Test-Path -LiteralPath $dstParent)) {{
            New-Item -ItemType Directory -Path $dstParent -Force | Out-Null
        }}
        Copy-Item -LiteralPath $f.FullName -Destination $dst -Force
        $copiedCount++
    }}

    $destExePath = Join-Path $targetDir 'Tools3000.exe'
    $flagPath = Join-Path $targetDir 'portable.flag'
    if (-not (Test-Path -LiteralPath $flagPath -PathType Leaf)) {{
        [System.IO.File]::WriteAllText($flagPath, "Tools3000 Portable Edition", (New-Object System.Text.UTF8Encoding($false)))
    }}

    $committed = $true
    Remove-Item -LiteralPath $backupDir -Recurse -Force -ErrorAction SilentlyContinue
    Write-UpdLog "[OK] Portable transactional update committed ($copiedCount files) into $targetDir"

    if ($relaunch -and (Test-Path -LiteralPath $destExePath -PathType Leaf)) {{
        Start-Process -FilePath $destExePath -WorkingDirectory $targetDir
    }}
}} catch {{
    Write-UpdLog "[ERROR] Portable update failed: $($_.Exception.Message)"
    if ($backupCreated -and -not $committed -and (Test-Path -LiteralPath $backupDir -PathType Container)) {{
        try {{
            foreach ($partial in @(Get-ChildItem -LiteralPath $targetDir -Force -ErrorAction SilentlyContinue)) {{
                if (Test-IsProtectedTopEntry $partial.Name $partial.PSIsContainer) {{ continue }}
                Remove-Item -LiteralPath $partial.FullName -Recurse -Force -ErrorAction SilentlyContinue
            }}
            foreach ($orig in @(Get-ChildItem -LiteralPath $backupDir -Force -ErrorAction SilentlyContinue)) {{
                Move-Item -LiteralPath $orig.FullName -Destination (Join-Path $targetDir $orig.Name) -Force
            }}
            Remove-Item -LiteralPath $backupDir -Recurse -Force -ErrorAction SilentlyContinue
        }} catch {{}}
    }}
    exit 1
}} finally {{
    if (Test-Path -LiteralPath $stageDir) {{
        Remove-Item -LiteralPath $stageDir -Recurse -Force -ErrorAction SilentlyContinue
    }}
}}
"#
    )
}

/// 预升级保险配置备份（写入 `data_dir/backups/pre_upgrade/` 并保留最近 5 份）。
pub(crate) fn ensure_pre_upgrade_safety_backup(
    data_dir: &Path,
    cfg: &ConfigStore,
) -> Option<PathBuf> {
    let backup_dir = data_dir.join("backups").join("pre_upgrade");
    let _ = fs::create_dir_all(&backup_dir);
    let ts = unix_now_secs();
    let dst = backup_dir.join(format!("pre_upgrade_config_{ts}.json"));
    let pretty = serde_json::to_string_pretty(&cfg.snapshot()).ok()?;
    atomic_write_str(&dst, &pretty).ok()?;

    if let Ok(rd) = fs::read_dir(&backup_dir) {
        let mut files: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .collect();
        files.sort();
        if files.len() > 5 {
            for old in files.iter().take(files.len() - 5) {
                let _ = fs::remove_file(old);
            }
        }
    }
    Some(dst)
}

/// 安装前 5 秒 `halted` 紧急熔断复核：若远端已紧急撤回该版本，立即阻止安装并删除 staged 包。
fn pre_install_halted_recheck(target_version: &str, cfg: &ConfigStore, airgap: bool) -> Result<(), String> {
    if airgap || target_version.trim().is_empty() {
        return Ok(());
    }
    #[cfg(any(test, feature = "test-hooks"))]
    let origin = std::env::var_os("TOOLS3000_UPDATE_GATEWAY_URL")
        .and_then(|s| s.into_string().ok())
        .and_then(|raw| parse_strict_loopback_test_origin(raw.trim()).map(|(_, _, v)| v))
        .unwrap_or_else(|| GATEWAY_ORIGIN.to_string());
    #[cfg(not(any(test, feature = "test-hooks")))]
    let origin = GATEWAY_ORIGIN.to_string();
    let beta = cfg.get_or("/general/receiveBetaUpdates", false);
    let url = format!(
        "{origin}/v1/latest?ch={}&cap=rollout1",
        if beta { "beta" } else { "stable" }
    );
    let Ok(resp) = http_client::http_request("GET", &url, &[], None, 5_000, 512 * 1024) else {
        // 离线或短暂网络抖动不误杀本地已验签包
        return Ok(());
    };
    if !(200..300).contains(&resp.status_code) {
        return Ok(());
    }
    let Ok(body) = String::from_utf8(resp.body) else {
        return Ok(());
    };
    if !validate_gateway_payload_json(&body) {
        return Ok(());
    }
    let Ok(doc) = serde_json::from_str::<Value>(&body) else {
        return Ok(());
    };
    let (_, _, _, extra_halted) = extract_gateway_policy_candidates(&doc);
    let dec = evaluate_halt_circuit_breaker(target_version, &extra_halted, 0, true);
    if dec.should_revoke_staged {
        return Err(format!("release_halted_before_install: {}", dec.reason));
    }
    Ok(())
}

/// 通过 Win32 `ShellExecuteExW("runas")` 启动安装包（脱离父进程 Job Object 并携带 `/SILENT ... /DIR=...`）。
#[cfg(windows)]
fn launch_setup_installer_elevated(exe_path: &Path, params: &str) -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::UI::Shell::{SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW};
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::PCWSTR;

    let to_w = |s: &OsStr| -> Vec<u16> { s.encode_wide().chain(std::iter::once(0)).collect() };
    let verb_w = to_w(OsStr::new("runas"));
    let file_w = to_w(exe_path.as_os_str());
    let params_w = to_w(OsStr::new(params));
    let dir_w = exe_path
        .parent()
        .map(|p| to_w(p.as_os_str()))
        .unwrap_or_else(|| vec![0]);

    let mut sei = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC,
        lpVerb: PCWSTR(verb_w.as_ptr()),
        lpFile: PCWSTR(file_w.as_ptr()),
        lpParameters: PCWSTR(params_w.as_ptr()),
        lpDirectory: PCWSTR(dir_w.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut sei) }
        .map_err(|e| format!("ShellExecuteExW(runas) failed: {e}"))
}

#[cfg(not(windows))]
fn launch_setup_installer_elevated(_exe_path: &Path, _params: &str) -> Result<(), String> {
    Err("only supported on Windows".to_string())
}

/// 脱离父进程 Job Object 启动便携版 PowerShell 就地更新脚本。
fn launch_portable_in_place_updater(
    zip_path: &Path,
    target_dir: &Path,
    data_dir: &Path,
) -> Result<u32, String> {
    let ps_exe = resolve_system_powershell_exe()?;
    let pid = std::process::id();
    let updates_dir = resolve_private_updates_dir(data_dir);
    let log_path = data_dir.join("logs").join("portable_update.log");
    let script = build_portable_updater_script(zip_path, target_dir, &log_path, pid, true);
    let script_path = create_private_updater_script_file(&updates_dir, &script)?;

    // 参数全量通过子进程环境传递，启动命令通过 UTF-16LE Base64 -EncodedCommand 传递，零路径语法拼接
    let bootstrap_cmd =
        "& $env:T3K_UPD_SCRIPT; Remove-Item -LiteralPath $env:T3K_UPD_SCRIPT -Force -ErrorAction SilentlyContinue";
    let encoded_cmd = encode_powershell_utf16le_base64(bootstrap_cmd);

    let mut cmd = std::process::Command::new(&ps_exe);
    cmd.env("T3K_UPD_SCRIPT", &script_path)
        .env("T3K_UPD_ZIP", zip_path)
        .env("T3K_UPD_TARGET", target_dir)
        .env("T3K_UPD_LOG", &log_path)
        .env("T3K_UPD_PARENT_PID", pid.to_string())
        .env("T3K_UPD_RELAUNCH", "1")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-ExecutionPolicy",
            "Bypass",
            "-EncodedCommand",
            &encoded_cmd,
        ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB);
    }
    let child = cmd.spawn().map_err(|e| {
        let _ = fs::remove_file(&script_path);
        format!("spawn portable PowerShell updater failed: {e}")
    })?;
    Ok(child.id())
}

// ── StarPrompt / Engagement 初始化与更新 ─────────────────────────────────────

/// 初始化 `/app/firstSeenUnix`（若为 0）并按 UTC 日历去重递增 `/engagement/activeDays`。
pub(crate) fn ensure_engagement_initialized_and_tick(cfg: &ConfigStore, data_dir: &Path) {
    let now_unix = unix_now_secs();
    if now_unix <= 0 {
        return;
    }
    let stored_first: i64 = cfg.get_or("/app/firstSeenUnix", 0);
    let config_mtime = fs::metadata(data_dir.join("config").join("config.json"))
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let resolved_first = if stored_first > 0 {
        stored_first
    } else {
        resolve_initial_first_seen_unix(now_unix, config_mtime)
    };
    if resolved_first > 0 && resolved_first != stored_first {
        let _ = cfg.set_value("/app/firstSeenUnix", json!(resolved_first));
    }

    let today = compute_utc_calendar_buckets(now_unix).day;
    let last_day: String = cfg.get_or("/engagement/lastActiveDay", String::new());
    if !today.is_empty() && today != last_day {
        let cur_days: i32 = cfg.get_or("/engagement/activeDays", 0);
        let _ = cfg.set_value("/engagement/activeDays", json!(cur_days.saturating_add(1)));
        let _ = cfg.set_value("/engagement/lastActiveDay", json!(today));
    }
}

#[allow(dead_code)]
pub(crate) fn record_engagement_core_action(cfg: &ConfigStore) {
    let cur: i32 = cfg.get_or("/engagement/coreActionCount", 0);
    let _ = cfg.set_value("/engagement/coreActionCount", json!(cur.saturating_add(1)));
}

// ── 槽 4 PrefInsightPolicy (/v1/pref) 与完整 4 槽真实隐私预览 ──────────────────

fn detect_windows_region_bucket() -> String {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetUserGeoID(geo_class: i32) -> i32;
            fn GetGeoInfoW(
                location: i32,
                geo_type: u32,
                lp_geo_data: *mut u16,
                cch_data: i32,
                lang_id: u16,
            ) -> i32;
        }
        const GEOCLASS_NATION: i32 = 16;
        const GEO_ISO2: u32 = 4;
        let geo_id = unsafe { GetUserGeoID(GEOCLASS_NATION) };
        if geo_id > 0 {
            let mut buf = [0u16; 16];
            let n = unsafe { GetGeoInfoW(geo_id, GEO_ISO2, buf.as_mut_ptr(), buf.len() as i32, 0) };
            if n >= 2 {
                let end = buf.iter().position(|&c| c == 0).unwrap_or((n as usize).min(buf.len()));
                let iso2 = String::from_utf16_lossy(&buf[..end]).trim().to_ascii_lowercase();
                if ALLOWED_PREF_TOP20_REGIONS.contains(&iso2.as_str()) {
                    return iso2;
                }
            }
        }
    }
    "other".to_string()
}

fn collect_pref_insight_fields(cfg: &ConfigStore) -> Value {
    let sh = match cfg
        .get_or("/search/homeViewMode", "files".to_string())
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "launcher" | "apps" => "launcher",
        "recent" => "recent",
        _ => "files",
    };
    let cp = match cfg
        .get_or("/capture/afterCaptureAction", "toolbar".to_string())
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "pin" => "pin",
        "copy" => "copy",
        "ocr" => "ocr",
        "translate" => "translate",
        _ => "toolbar",
    };
    let cg = if !cfg.get_or("/capture/autoDetectWindow", true) {
        "off"
    } else {
        match cfg
            .get_or("/capture/elementDetectGranularity", "standard".to_string())
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "fine" | "deep" => "fine",
            "off" | "none" => "off",
            _ => "std",
        }
    };
    let sw = if cfg.get_or("/search/takeoverWinS", false) {
        "1"
    } else {
        "0"
    };
    let raw_prov = cfg
        .get_or("/translate/provider", "openai".to_string())
        .trim()
        .to_ascii_lowercase();
    let base_url = cfg
        .get_or("/translate/openaiBaseUrl", String::new())
        .trim()
        .to_ascii_lowercase();
    let tm = if raw_prov == "ollama"
        || base_url.contains("127.0.0.1")
        || base_url.contains("localhost")
    {
        "local"
    } else if raw_prov == "auto_free"
        || raw_prov == "edge_free"
        || raw_prov == "google_free"
        || raw_prov == "index_translate"
        || base_url.contains("index-translate.bilibili.com")
    {
        "free"
    } else {
        "byok"
    };
    let sm = match cfg
        .get_or("/search/memoryMode", "idle_trim".to_string())
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "full" | "always_hot" => "full",
        "stop" | "auto_stop" => "stop",
        _ => "trim",
    };
    let mat = match cfg
        .get_or("/general/surfaceMaterial", "mica".to_string())
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "acrylic" => "acrylic",
        "solid" | "pure_paper" | "warm_paper" => "solid",
        _ => "mica",
    };
    let rg = detect_windows_region_bucket();

    json!({
        "sh": sh,
        "cp": cp,
        "cg": cg,
        "sw": sw,
        "tm": tm,
        "sm": sm,
        "mat": mat,
        "rg": rg,
    })
}

fn collect_real_env_snapshot(cfg: &ConfigStore, profile: &ResourceProfileSnapshot) -> EnvInsightSnapshot {
    let monitors = crate::settings_compat_rpc::enumerate_system_monitors();
    let mon_count = (monitors.len() as i32).max(1);
    let max_dpi_pct = monitors
        .iter()
        .filter_map(|m| m.get("scale").and_then(Value::as_f64))
        .map(|s| (s * 100.0).round() as i32)
        .max()
        .unwrap_or(100);
    let has_hdd = profile.hardware.system_drive_rotational;
    let has_ssd = !has_hdd;
    EnvInsightSnapshot {
        disk_topology: classify_disk_topology(has_ssd, has_hdd).to_string(),
        monitor_bucket: classify_monitor_count_bucket(mon_count).to_string(),
        dpi_bucket: classify_dpi_scale_bucket(max_dpi_pct).to_string(),
        ram_bucket: classify_ram_bucket(profile.hardware.total_phys_memory_bytes).to_string(),
        theme: cfg.get_or("/general/theme", "system".to_string()),
        elevated: crate::elevation::is_current_process_elevated(),
    }
}

fn collect_real_mod_snapshot(cfg: &ConfigStore, data_dir: &Path) -> ModInsightSnapshot {
    let mut codes: Vec<String> = Vec::new();
    let checks: &[(&str, &str, bool)] = &[
        ("/capture/enabled", "cap", true),
        ("/clipboard/enabled", "clp", true),
        ("/todo/enabled", "tdo", true),
        ("/gesture/enabled", "gst", true),
        ("/textExpander/enabled", "tex", true),
        ("/windowManager/enabled", "wmk", false),
        ("/keyboardRemapper/enabled", "krm", false),
        ("/search/enabled", "sch", true),
        ("/dialog/enabled", "dlg", true),
        ("/quickLook/enabled", "qlk", true),
        ("/picasa_viewer/enabled", "pic", false),
        ("/keycast/enabled", "kcs", true),
        ("/spotlight/enabled", "spt", true),
        ("/remote_boost/enabled", "rmt", false),
    ];
    for &(ptr, code, default_on) in checks {
        if cfg.get_or(ptr, default_on) && is_whitelisted_feature_usage_code(code) {
            codes.push(code.to_string());
        }
    }
    if cfg
        .get_value("/search/pinnedItems")
        .and_then(|v| v.as_array().map(|a| !a.is_empty()))
        .unwrap_or(false)
        && is_whitelisted_feature_usage_code("use_sch_pin")
    {
        codes.push("use_sch_pin".to_string());
    }
    if cfg.get_or("/search/externalApiEnabled", false)
        && is_whitelisted_feature_usage_code("use_cli_mcp")
    {
        codes.push("use_cli_mcp".to_string());
    }
    if (cfg.get_or("/backup/enabled", false) || cfg.get_or("/backup/autoBackupOnExit", false))
        && is_whitelisted_feature_usage_code("use_backup")
    {
        codes.push("use_backup".to_string());
    }

    let ocr_status = super::ocr_models_mgr::build_ocr_model_status(data_dir, Some(cfg));
    let ocr_backend = match ocr_status
        .get("activeBackend")
        .and_then(Value::as_str)
        .unwrap_or("winrt_ocr")
    {
        "ort_dml_gpu" => "winml_gpu",
        "ort_cpu" => "winml_cpu",
        _ => "none",
    }
    .to_string();

    // 严守 DEMAND_START：仅读本地缓存文件数统计，绝不唤醒搜索服务
    let last_files: u64 = cfg.get_or("/search/lastIndexedFiles", 0);
    let index_scale = if !cfg.get_or("/search/enabled", true) || last_files == 0 {
        "off"
    } else if last_files < 500_000 {
        "lt500k"
    } else if last_files <= 2_000_000 {
        "500k_2m"
    } else {
        "gt2m"
    }
    .to_string();

    ModInsightSnapshot {
        enabled_module_codes: codes,
        ocr_backend,
        index_scale,
        catalog_rev: BUILTIN_MODULE_CATALOG_REV,
    }
}

fn detect_windows_os_class() -> String {
    #[cfg(windows)]
    {
        #[repr(C)]
        struct RtlOsVersionInfoW {
            dw_os_version_info_size: u32,
            dw_major_version: u32,
            dw_minor_version: u32,
            dw_build_number: u32,
            dw_platform_id: u32,
            sz_csd_version: [u16; 128],
        }
        #[link(name = "ntdll")]
        unsafe extern "system" {
            fn RtlGetVersion(lp_version_information: *mut RtlOsVersionInfoW) -> i32;
        }
        let mut info = RtlOsVersionInfoW {
            dw_os_version_info_size: std::mem::size_of::<RtlOsVersionInfoW>() as u32,
            dw_major_version: 0,
            dw_minor_version: 0,
            dw_build_number: 0,
            dw_platform_id: 0,
            sz_csd_version: [0u16; 128],
        };
        if unsafe { RtlGetVersion(&mut info) } == 0 {
            if info.dw_major_version > 10
                || (info.dw_major_version == 10 && info.dw_build_number >= 22000)
            {
                return "w11".to_string();
            }
            if info.dw_major_version == 10 {
                return "w10".to_string();
            }
        }
    }
    "w11".to_string()
}

/// 供 `UpdateService::set_privacy_ping_snapshot_provider` 注入的真实运行时硬件/模块快照采集函数。
pub(crate) fn build_privacy_ping_runtime_snapshot(
    cfg: &ConfigStore,
    data_dir: &Path,
    profile: &ResourceProfileSnapshot,
) -> t3k_update::module::PrivacyPingRuntimeSnapshot {
    let ui_lang = cfg.get_or("/general/language", "zh-CN".to_string());
    t3k_update::module::PrivacyPingRuntimeSnapshot {
        os_class: detect_windows_os_class(),
        os_primary_lang: ui_lang,
        env_snap: collect_real_env_snapshot(cfg, profile),
        mod_snap: collect_real_mod_snapshot(cfg, data_dir),
    }
}

/// 构造完整 4 槽隐私透明预览（真实硬件快照 + 真实启用模块 + 槽 4 `PrefInsightPolicy` `/v1/pref`）。
pub(crate) fn build_full_privacy_ping_preview(
    cfg: &ConfigStore,
    data_dir: &Path,
    profile: &ResourceProfileSnapshot,
    is_portable: bool,
) -> Value {
    let now_unix = unix_now_secs();
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    };
    let ui_lang = cfg.get_or("/general/language", "zh-CN".to_string());
    let pkg_channel = if is_portable { "portable" } else { "setup" };
    let runtime_snap = build_privacy_ping_runtime_snapshot(cfg, data_dir, profile);

    let preview = build_privacy_ping_preview(
        cfg,
        &PrivacyPingPreviewContext {
            now_unix,
            arch,
            os_class: &runtime_snap.os_class,
            ui_lang: &ui_lang,
            os_primary_lang: &runtime_snap.os_primary_lang,
            pkg_channel,
            env_snap: &runtime_snap.env_snap,
            mod_snap: &runtime_snap.mod_snap,
        },
    );

    let pref_fields = collect_pref_insight_fields(cfg);
    let pref_query = format!(
        "/v1/pref?sh={}&cp={}&cg={}&sw={}&tm={}&sm={}&mat={}&rg={}",
        pref_fields["sh"].as_str().unwrap_or("files"),
        pref_fields["cp"].as_str().unwrap_or("toolbar"),
        pref_fields["cg"].as_str().unwrap_or("std"),
        pref_fields["sw"].as_str().unwrap_or("0"),
        pref_fields["tm"].as_str().unwrap_or("free"),
        pref_fields["sm"].as_str().unwrap_or("trim"),
        pref_fields["mat"].as_str().unwrap_or("mica"),
        pref_fields["rg"].as_str().unwrap_or("other"),
    );
    let pref_url = format!("{GATEWAY_ORIGIN}{pref_query}");
    let last_pref_month: String = cfg.get_or("/update/lastPrefPingMonth", String::new());
    let sent_this_month = !preview.current_month.is_empty() && last_pref_month == preview.current_month;
    let first_seen: i64 = cfg.get_or("/app/firstSeenUnix", 0);
    let age_secs = if first_seen > 0 {
        now_unix.saturating_sub(first_seen)
    } else {
        0
    };
    let waiting_steady = age_secs < STEADY_STATE_MIN_AGE_SECS;
    let rem_hours = if waiting_steady {
        (STEADY_STATE_MIN_AGE_SECS - age_secs + 3599) / 3600
    } else {
        0
    };

    let mut out = serde_json::to_value(&preview).unwrap_or_else(|_| json!({}));
    if let Some(obj) = out.as_object_mut() {
        obj.insert("prefUrl".to_string(), json!(pref_url.clone()));
        if let Some(slots) = obj.get_mut("slots").and_then(Value::as_object_mut) {
            slots.insert(
                "pref".to_string(),
                json!({
                    "active": preview.check_updates_enabled && preview.anonymous_ping_enabled && !waiting_steady && !sent_this_month,
                    "endpoint": "/v1/pref",
                    "url": pref_url,
                    "cadence": "monthly_after_72h_steady_state",
                    "privacyNote": "Physically decoupled from version/OS/hardware/modules; 8 coarse enum & Top-20 region whitelist fields only (sh/cp/cg/sw/tm/sm/mat/rg); zero device ID/IP/user content.",
                    "sentThisMonth": sent_this_month,
                    "waitingSteadyState": waiting_steady,
                    "remainingHours": rem_hours,
                    "fields": pref_fields,
                }),
            );
        }
    }
    out
}

/// 注册强化后的 `app.downloadUpdate` 与 `app.installUpdate`（并初始化 `/app/firstSeenUnix` 与 `/engagement/*`）。
pub(crate) fn register(root: &HostCompositionRoot) -> Result<(), String> {
    let data_dir = root.supervisor().data_dir().to_path_buf();
    ensure_engagement_initialized_and_tick(&root.config(), &data_dir);

    let coord_cb = root.coordinator();
    let reg_cb = root.registry();
    let cfg_cb = root.config();
    let upd_service = root.update_service();
    upd_service.set_state_change_handler(Arc::new(move |snap| {
        let _ = t3k_update::module::sync_update_channel_from_config(&cfg_cb);
        coord_cb.sync_tray_settings_from_config();
        coord_cb.sync_update_badge_to_tray();
        if let Ok(payload) = serde_json::to_value(snap) {
            let _ = reg_cb.send_resident_envelope(
                crate::managed_registry::ResidentRole::GpuiHost,
                &t3k_ipc::HostEnvelope::event("update", "update:stateChanged", payload),
                t3k_ipc::OutboundPriority::Normal,
            );
        }
    }));

    let comp_dl = root.compliance();
    let cfg_dl = root.config();
    let upd_dl = root.update_service();
    let dir_dl = data_dir.clone();
    root.register_host_fn("app.downloadUpdate", move |req| {
        let snap = upd_dl.state_snapshot();
        let url = req
            .payload
            .get("downloadUrl")
            .or_else(|| req.payload.get("url"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| (!snap.download_url.is_empty()).then_some(snap.download_url.clone()))
            .or_else(|| {
                cfg_dl
                    .get_value("/update/downloadUrl")
                    .and_then(|v| v.as_str().map(str::to_string))
                    .filter(|s| !s.trim().is_empty())
            });
        check_airgap(
            &comp_dl,
            &cfg_dl,
            "app.downloadUpdate",
            url.as_deref().unwrap_or("update.download"),
        )?;
        let Some(dl_url) = url else {
            return Ok(json!({
                "success": false,
                "status": snap.status,
                "readyToInstall": false,
                "error": "no update downloadUrl available; check for updates first",
            }));
        };

        // 严格白名单校验下载源，杜绝任意外部 URL 劫持
        if !is_trusted_release_download_url(&dl_url) {
            comp_dl.record_audit("app.downloadUpdate", &dl_url, "UNTRUSTED_DOWNLOAD_URL", "L2");
            let _ = cfg_dl.set_value("/update/lastErrorUnix", json!(unix_now_secs()));
            return Err(RpcError::new(
                "UNTRUSTED_DOWNLOAD_URL",
                format!("untrusted release download URL rejected: {}", extract_url_host(&dl_url)),
            ));
        }

        let raw_name = req
            .payload
            .get("assetName")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.contains(['/', '\\', ':']) && !s.contains(".."))
            .map(str::to_string)
            .or_else(|| (!snap.asset_name.is_empty()).then_some(snap.asset_name.clone()))
            .unwrap_or_else(|| {
                dl_url
                    .rsplit('/')
                    .next()
                    .and_then(|seg| seg.split('?').next())
                    .filter(|s| !s.is_empty() && !s.contains(".."))
                    .unwrap_or("Tools3000-Update.exe")
                    .to_string()
            });
        let updates_dir = dir_dl.join("updates");
        let _ = fs::create_dir_all(&updates_dir);
        let dest = updates_dir.join(&raw_name);
        let part_path = updates_dir.join(format!("{raw_name}.part"));

        if req
            .payload
            .get("dryRunForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            return Ok(json!({
                "success": true,
                "dryRun": true,
                "downloadUrl": dl_url,
                "dest": dest.display().to_string(),
            }));
        }

        let mut manifest_state = AuthoritativeManifestState::default();
        // 仅在测试或显式 test-hooks 特性下允许从 RPC payload 注入清单/签名，正式 Release 构建必须直连权威源验签
        #[cfg(any(test, feature = "test-hooks"))]
        {
            if let Some(m_txt) = req.payload.get("manifestText").and_then(Value::as_str) {
                manifest_state.sums_body = m_txt.to_string();
                if let Some(sha) = extract_expected_sha256_for_asset(m_txt, &raw_name) {
                    manifest_state.expected_sha256 = sha;
                }
            }
            if let Some(m_sig) = req.payload.get("manifestSignature").and_then(Value::as_str)
                && !m_sig.trim().is_empty()
            {
                manifest_state.sig_body = m_sig.to_string();
                manifest_state.ed25519_sig_present = true;
                if !manifest_state.sums_body.is_empty() {
                    match verify_manifest_ed25519(manifest_state.sums_body.as_bytes(), m_sig) {
                        Ok(kid) => {
                            manifest_state.ed25519_sig_valid = true;
                            manifest_state.ed25519_key_id = kid;
                        }
                        Err(e) => {
                            manifest_state.ed25519_sig_valid = false;
                            manifest_state.ed25519_fail_reason = e;
                        }
                    }
                }
            }
        }

        let mirror_enabled = cfg_dl.get_or("/general/updateMirrorEnabled", true);
        let proxy_url = cfg_dl
            .get_value("/network/proxyUrl")
            .and_then(|v| {
                v.as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            });

        let derived_manifest_urls = derive_release_manifest_urls(&dl_url);
        if needs_manifest_or_signature_fetch(&manifest_state)
            && let Some((ref sums_url, ref sig_url)) = derived_manifest_urls
        {
            fetch_authoritative_manifest_multi_source(
                sums_url,
                sig_url,
                &raw_name,
                mirror_enabled,
                proxy_url.as_deref(),
                &mut manifest_state,
            );
        }

        // 若已经拿到 .sig 且 Ed25519 验签失败，下载前直接熔断拒绝
        if manifest_state.ed25519_sig_present && !manifest_state.ed25519_sig_valid {
            let _ = cfg_dl.set_value("/update/lastErrorUnix", json!(unix_now_secs()));
            let fail_reason = if manifest_state.ed25519_fail_reason.is_empty() {
                "ed25519_invalid".to_string()
            } else {
                manifest_state.ed25519_fail_reason
            };
            let mut err_snap = snap;
            err_snap.status = "error".to_string();
            err_snap.ready_to_install = false;
            err_snap.error = "signatureInvalid".to_string();
            err_snap.verification_detail = fail_reason.clone();
            err_snap.manual_upgrade_recommended = true;
            upd_dl.set_state(err_snap);
            return Err(RpcError::new(
                "UPDATE_SIGNATURE_INVALID",
                fail_reason,
            ));
        }

        // 走统一韧性续传下载器（Range 断点续传 + CNB/R2/GitHub 双区竞速 + 看门狗）
        let mirrors = build_update_download_mirrors(&dl_url, mirror_enabled);
        let dl_opts = ResilientDownloadOptions {
            user_agent: "Tools3000/1.7 (UpdateDownloader)".to_string(),
            proxy_url: proxy_url.clone(),
            max_file_bytes: 512 * 1024 * 1024,
            ..Default::default()
        };
        let cancel = DownloadCancelToken::new();
        let outcome = download_to_part_file(&mirrors, &part_path, &dl_opts, Some(&cancel), |_| {});
        if !outcome.success {
            let _ = cfg_dl.set_value("/update/lastErrorUnix", json!(unix_now_secs()));
            return Err(RpcError::new("UPDATE_DOWNLOAD_FAILED", outcome.error));
        }

        // #420 二次补拉不变量：下载完成后若尚未拿到 `.sig` 且远端未明确 404，再次尝试多源补拉
        if needs_manifest_or_signature_fetch(&manifest_state)
            && let Some((ref sums_url, ref sig_url)) = derived_manifest_urls
        {
            fetch_authoritative_manifest_multi_source(
                sums_url,
                sig_url,
                &raw_name,
                mirror_enabled,
                proxy_url.as_deref(),
                &mut manifest_state,
            );
        }

        let actual_sha = compute_file_sha256_hex(&part_path)
            .map_err(|e| RpcError::new("UPDATE_HASH_FAILED", e.to_string()))?;
        let is_exe = raw_name.to_ascii_lowercase().ends_with(".exe");
        let sha_checked = !manifest_state.expected_sha256.is_empty();
        let sha_matched = sha_checked
            && manifest_state
                .expected_sha256
                .eq_ignore_ascii_case(&actual_sha);
        let auth_insp = if is_exe {
            crate::update_authenticode::inspect_authenticode_for_update_policy(&part_path, None)
        } else {
            crate::update_authenticode::AuthenticodePolicyInspection {
                host_tier: HostAuthenticodeTier::Unsigned,
                target_state: TargetAuthenticodeState::NotApplicable,
                ..Default::default()
            }
        };

        // 强制 Ed25519 + SHA-256 + Windows Authenticode 单调信任棘轮裁决（严禁通过漏传 manifest 绕过验签）
        let trust_decision = evaluate_update_trust_policy(&UpdateTrustPolicyInput {
            is_exe,
            require_signature: true,
            sha256_checked: sha_checked,
            sha256_matched: sha_matched,
            ed25519_sig_present: manifest_state.ed25519_sig_present,
            ed25519_sig_valid: manifest_state.ed25519_sig_valid,
            ed25519_sig_fetch_transient_failure: manifest_state.ed25519_sig_fetch_transient_failure,
            ed25519_fail_reason: manifest_state.ed25519_fail_reason.clone(),
            host_tier: auth_insp.host_tier,
            target_auth_state: auth_insp.target_state,
            target_auth_reason: auth_insp.reason,
        });

        let signature_enforced_ok = trust_decision.allowed
            && sha_matched
            && (manifest_state.ed25519_sig_valid
                || trust_decision.trust_mode == "public_ca_only"
                || trust_decision.trust_mode == "matched_host_signer");
        if !signature_enforced_ok {
            let _ = cfg_dl.set_value("/update/lastErrorUnix", json!(unix_now_secs()));
            clear_staged_installer_state(&cfg_dl);
            if !trust_decision.preserve_downloaded_asset {
                let _ = fs::remove_file(&part_path);
            }
            let err_code = if !trust_decision.error_code.is_empty() {
                trust_decision.error_code
            } else if !manifest_state.ed25519_sig_valid {
                "signatureInvalid".to_string()
            } else {
                "checksumMismatch".to_string()
            };
            let detail = if !trust_decision.detail.is_empty() {
                trust_decision.detail
            } else {
                "ed25519_manifest_verification_required".to_string()
            };
            let mut err_snap = snap;
            err_snap.status = "error".to_string();
            err_snap.ready_to_install = false;
            err_snap.error = err_code.clone();
            err_snap.verification_detail = detail.clone();
            err_snap.manual_upgrade_recommended = err_code == "signatureInvalid";
            upd_dl.set_state(err_snap);
            return Err(RpcError::new(
                if err_code == "checksumMismatch" {
                    "UPDATE_SHA256_MISMATCH"
                } else {
                    "UPDATE_SIGNATURE_INVALID"
                },
                detail,
            ));
        }

        atomic_move_part_to_dest(&part_path, &dest)
            .map_err(|e| RpcError::new("UPDATE_STAGE_MOVE_FAILED", e))?;

        persist_staged_installer_state(
            &cfg_dl,
            &dest,
            &actual_sha,
            &trust_decision.trust_mode,
        );
        if !snap.latest_version.is_empty() {
            let _ = cfg_dl.set_value("/update/latestVersion", json!(snap.latest_version));
        }
        if !snap.release_url.is_empty() {
            let _ = cfg_dl.set_value("/update/releaseUrl", json!(snap.release_url));
        }
        let _ = cfg_dl.set_value("/update/assetName", json!(raw_name));
        let mut next_snap = snap;
        next_snap.status = "readyToInstall".to_string();
        next_snap.ready_to_install = true;
        next_snap.progress = 100;
        next_snap.staged_installer_path = dest.display().to_string();
        next_snap.error.clear();
        next_snap.verification_detail = trust_decision.trust_mode.clone();
        next_snap.manual_upgrade_recommended = false;
        next_snap.normalize_status();
        upd_dl.set_state(next_snap);

        comp_dl.record_audit("app.downloadUpdate", dest.display().to_string(), "ok", "L2");
        t3k_info!(
            "[OK] 更新包完成断点续传与 Ed25519+SHA256 验签: file={}, mode={}",
            dest.display(),
            trust_decision.trust_mode
        );
        Ok(json!({
            "success": true,
            "status": "readyToInstall",
            "readyToInstall": true,
            "stagedInstaller": dest.display().to_string(),
            "bytes": outcome.bytes_written,
            "sha256": actual_sha,
            "verifiedManifest": true,
            "trustMode": trust_decision.trust_mode,
        }))
    })?;

    let comp_inst = root.compliance();
    let cfg_inst = root.config();
    let upd_inst = root.update_service();
    let sd_inst = root.shutdown();
    let dir_inst = data_dir;
    root.register_host_fn("app.installUpdate", move |req| {
        let installer_path = req
            .payload
            .get("installerPath")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let staged = if installer_path.is_empty() {
            cfg_inst
                .get_value("/update/stagedInstallerPath")
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_default()
        } else {
            installer_path.to_string()
        };
        if staged.is_empty() || !Path::new(&staged).is_file() {
            return Ok(json!({
                "success": false,
                "error": "no verified update installer staged",
            }));
        }

        // 1. 强制校验 staged 路径必须位于受管 updates/ 目录内（防路径穿越）
        let updates_dir = dir_inst.join("updates");
        let staged_path = PathBuf::from(&staged);
        if !is_path_inside_updates_dir(&updates_dir, &staged_path) {
            comp_inst.record_audit("app.installUpdate", &staged, "PATH_TRAVERSAL_BLOCKED", "L2");
            return Err(RpcError::new(
                "INVALID_INSTALLER_PATH",
                "installer path must reside inside managed updates directory",
            ));
        }

        let dry_run = req
            .payload
            .get("dryRunForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let snap = upd_inst.state_snapshot();
        let airgap = comp_inst.is_airgap_mode_enabled(&cfg_inst);

        // 2. 安装前 5 秒 halted 复核
        if !dry_run
            && let Err(halt_reason) =
                pre_install_halted_recheck(&snap.latest_version, &cfg_inst, airgap)
        {
            let _ = fs::remove_file(&staged_path);
            clear_staged_installer_state(&cfg_inst);
            let mut halted_snap = snap;
            halted_snap.has_update = false;
            halted_snap.status = "halted".to_string();
            halted_snap.ready_to_install = false;
            halted_snap.rollout_halted = true;
            halted_snap.error = halt_reason.clone();
            upd_inst.set_state(halted_snap);
            comp_inst.record_audit("app.installUpdate", &staged, "HALTED_REVOKED", "L2");
            return Ok(json!({
                "success": false,
                "halted": true,
                "status": "halted",
                "error": halt_reason,
            }));
        }

        // 2.5 抗 TOCTOU 禁写共享锁定 + SHA-256 二次校验 + .exe Authenticode 复检（保持只读锁直至启动完成）
        let is_zip = staged_path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("zip"));
        let expected_staged_sha = cfg_inst
            .get_value("/update/stagedInstallerSha256")
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        let expected_trust_mode = cfg_inst
            .get_value("/update/stagedInstallerTrustMode")
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        let _locked_staged_file = match verify_and_lock_staged_installer(
            &staged_path,
            &expected_staged_sha,
            &expected_trust_mode,
            is_zip,
            None,
        ) {
            Ok(f) => f,
            Err(integrity_err) => {
                let _ = fs::remove_file(&staged_path);
                clear_staged_installer_state(&cfg_inst);
                let err_code = if integrity_err.contains("sha256") {
                    "checksumMismatch".to_string()
                } else {
                    "signatureInvalid".to_string()
                };
                let mut err_snap = snap;
                err_snap.ready_to_install = false;
                err_snap.status = "error".to_string();
                err_snap.error = err_code.clone();
                err_snap.verification_detail = integrity_err.clone();
                err_snap.manual_upgrade_recommended = err_code == "signatureInvalid";
                upd_inst.set_state(err_snap);
                comp_inst.record_audit("app.installUpdate", &staged, "INTEGRITY_CHECK_FAILED", "L2");
                return Err(RpcError::new("UPDATE_INTEGRITY_FAILED", integrity_err));
            }
        };

        // 3. 预升级保险备份
        let pre_backup = ensure_pre_upgrade_safety_backup(&dir_inst, &cfg_inst);

        comp_inst.record_audit(
            "app.installUpdate",
            &staged,
            if dry_run { "dry_run" } else { "launched" },
            "L2",
        );
        if dry_run {
            return Ok(json!({
                "success": true,
                "dryRun": true,
                "stagedInstaller": staged,
                "isPortableZip": is_zip,
                "preUpgradeBackupPath": pre_backup.map(|p| p.display().to_string()),
                "readyToApply": true,
            }));
        }

        let install_dir = crate::supervisor::resolve_host_bin_dir();
        let launcher_pid = if is_zip {
            // 便携版 .zip：生成事务型 PowerShell 脚本并脱离 Job Object 拉起，绝不 Command::new(".zip")
            Some(
                launch_portable_in_place_updater(&staged_path, &install_dir, &dir_inst)
                    .map_err(|e| RpcError::new("PORTABLE_UPDATER_FAILED", e))?,
            )
        } else {
            // 安装版 .exe：构造规范参数并经 ShellExecuteExW("runas") 提权脱离 Job 拉起
            let params = build_installer_parameters_for_dir(&install_dir);
            launch_setup_installer_elevated(&staged_path, &params)
                .map_err(|e| RpcError::new("INSTALLER_LAUNCH_FAILED", e))?;
            None
        };

        sd_inst.request_manual_quit();
        Ok(json!({
            "success": true,
            "stagedInstaller": staged,
            "isPortableZip": is_zip,
            "installerPid": launcher_pid,
            "preUpgradeBackupPath": pre_backup.map(|p| p.display().to_string()),
            "readyToApply": true,
        }))
    })?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cnb_and_dl_tools3000_org_mirrors_are_trusted_and_scheduled_in_multi_region_order() {
        let gh_url =
            "https://github.com/yuan278501381/Tools3000/releases/download/v1.7.26/Tools3000-v1.7.26-Setup.exe";
        let dl_url =
            "https://dl.tools3000.org/releases/v1.7.26/Tools3000-v1.7.26-Setup.exe";
        let cnb_url =
            "https://cnb.cool/yuan278501381/Tools3000/-/releases/download/v1.7.26/Tools3000-v1.7.26-Setup.exe";

        assert!(is_trusted_release_download_url(gh_url));
        assert!(is_trusted_release_download_url(dl_url));
        assert!(is_trusted_release_download_url(cnb_url));
        assert!(!is_trusted_release_download_url(
            "http://cnb.cool/yuan278501381/Tools3000/-/releases/download/v1.7.26/Tools3000-v1.7.26-Setup.exe"
        ));
        assert!(!is_trusted_release_download_url(
            "https://cnb.cool/other-org/Tools3000/-/releases/download/v1.7.26/Tools3000-v1.7.26-Setup.exe"
        ));
        assert!(!is_trusted_release_download_url(
            "http://dl.tools3000.org/releases/v1.7.26/Tools3000-v1.7.26-Setup.exe"
        ));
        assert!(!is_trusted_release_download_url(
            "https://dl.tools3000.org.evil.example/releases/v1.7.26/a.exe"
        ));
        assert!(!is_trusted_release_download_url(
            "https://dl.tools3000.org/releases/v1.7.26/../evil.exe"
        ));

        // 严禁放行未限定仓库前缀的通用 GitHub 对象域或第三方通用反代
        assert!(!is_trusted_release_download_url(
            "https://objects.githubusercontent.com/github-production-release-asset-2e65be/evil/payload.exe"
        ));
        assert!(!is_trusted_release_download_url(
            "https://release-assets.githubusercontent.com/12345/evil.exe"
        ));
        assert!(!is_trusted_release_download_url(
            "https://github-releases.githubusercontent.com/12345/evil.exe"
        ));
        assert!(!is_trusted_release_download_url(
            "https://gh-proxy.com/https://github.com/yuan278501381/tools3000/releases/download/v1.7.26/a.exe"
        ));
        assert!(!is_trusted_release_download_url(
            "https://mirror.ghproxy.com/https://github.com/yuan278501381/tools3000/releases/download/v1.7.26/a.exe"
        ));
        assert!(!is_trusted_release_download_url(
            "https://ghfast.top/https://github.com/other-user/other-repo/releases/download/v1.0.0/evil.exe"
        ));
        assert!(is_trusted_release_download_url(
            "https://ghfast.top/https://github.com/yuan278501381/tools3000/releases/download/v1.7.26/Tools3000-v1.7.26-Setup.exe"
        ));
        assert!(is_trusted_release_download_url(
            "https://api.tools3000.org/v1/latest"
        ));

        // 中国大陆直连：CNB -> dl.tools3000.org -> ghfast -> GitHub
        let cn_mirrors = build_update_download_mirrors_for_region(gh_url, true, MirrorRegion::China);
        assert_eq!(cn_mirrors.len(), 4);
        assert_eq!(cn_mirrors[0].url, cnb_url);
        assert_eq!(cn_mirrors[0].region, MirrorRegion::China);
        assert_eq!(cn_mirrors[0].label, "cnb-china-mirror");
        assert_eq!(cn_mirrors[1].url, dl_url);
        assert_eq!(cn_mirrors[1].region, MirrorRegion::China);
        assert_eq!(cn_mirrors[1].label, "dl-tools3000-r2");
        assert_eq!(cn_mirrors[2].label, "ghfast-mirror");
        assert_eq!(cn_mirrors[3].url, gh_url);
        assert_eq!(cn_mirrors[3].region, MirrorRegion::Global);
        assert_eq!(cn_mirrors[3].label, "github-direct");

        // 全球非大陆 / 未判定：GitHub -> dl.tools3000.org（全球边缘）优先，不打扰海外用户
        let gl_mirrors = build_update_download_mirrors_for_region(gh_url, true, MirrorRegion::Global);
        assert_eq!(gl_mirrors.len(), 4);
        assert_eq!(gl_mirrors[0].url, gh_url);
        assert_eq!(gl_mirrors[0].region, MirrorRegion::Global);
        assert_eq!(gl_mirrors[1].url, dl_url);
        assert_eq!(gl_mirrors[1].region, MirrorRegion::Global);
        assert_eq!(gl_mirrors[2].url, cnb_url);
        assert_eq!(gl_mirrors[2].region, MirrorRegion::China);

        // 从 dl.tools3000.org 或 cnb.cool 触发时都能按区域还原完整 4 源多活列表
        let from_r2 = build_update_download_mirrors_for_region(dl_url, true, MirrorRegion::China);
        assert_eq!(from_r2.len(), 4);
        assert_eq!(from_r2[0].url, cnb_url);
        assert_eq!(from_r2[3].url, gh_url);

        let from_cnb = build_update_download_mirrors_for_region(cnb_url, true, MirrorRegion::Global);
        assert_eq!(from_cnb.len(), 4);
        assert_eq!(from_cnb[0].url, gh_url);
        assert_eq!(from_cnb[1].url, dl_url);
        assert_eq!(from_cnb[2].url, cnb_url);

        let disabled = build_update_download_mirrors(gh_url, false);
        assert_eq!(disabled.len(), 1);
        assert_eq!(disabled[0].url, gh_url);

        // 清单与签名多源顺序：仅 China 优先 cnb.cool；Global 与 Auto 默认优先 github.com -> dl.tools3000.org
        let sums_gh = "https://github.com/yuan278501381/Tools3000/releases/download/v1.7.26/SHA256SUMS.txt";
        let sig_gh = "https://github.com/yuan278501381/Tools3000/releases/download/v1.7.26/SHA256SUMS.txt.sig";
        let cn_pairs = build_manifest_source_pairs(sums_gh, sig_gh, true, MirrorRegion::China);
        assert_eq!(cn_pairs.len(), 3);
        assert!(cn_pairs[0].0.starts_with(OFFICIAL_CNB_RELEASES_CANONICAL_PREFIX));
        assert!(cn_pairs[1].0.starts_with(OFFICIAL_R2_RELEASES_PREFIX));
        assert!(cn_pairs[2].0.starts_with(GITHUB_RELEASE_DOWNLOAD_CANONICAL_PREFIX));

        for region in [MirrorRegion::Global, MirrorRegion::Auto] {
            let gl_pairs = build_manifest_source_pairs(sums_gh, sig_gh, true, region);
            assert_eq!(gl_pairs.len(), 3);
            assert!(gl_pairs[0].0.starts_with(GITHUB_RELEASE_DOWNLOAD_CANONICAL_PREFIX));
            assert!(gl_pairs[1].0.starts_with(OFFICIAL_R2_RELEASES_PREFIX));
            assert!(gl_pairs[2].0.starts_with(OFFICIAL_CNB_RELEASES_CANONICAL_PREFIX));
        }
    }

    #[test]
    fn verify_and_lock_staged_installer_prevents_toctou_and_rejects_mismatch() {
        let tmp_dir = std::env::temp_dir().join(format!(
            "t3k_staged_toctou_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp_dir);
        fs::create_dir_all(&tmp_dir).expect("mkdir");

        // 1. 生成合法内存 ZIP（用最小 PK\x03\x04 占位并计算真实 SHA-256），验证锁定期间禁止写入/删除
        let zip_path = tmp_dir.join("Tools3000-v1.7.26-win-x64-portable.zip");
        let payload = b"PK\x03\x04_STAGED_ZIP_TEST_PAYLOAD";
        fs::write(&zip_path, payload).expect("write zip");
        let expected_sha = t3k_update::compute_sha256_hex(payload);

        let cfg = ConfigStore::new();
        persist_staged_installer_state(&cfg, &zip_path, &expected_sha, "ed25519_verified");
        assert_eq!(
            cfg.get_value("/update/stagedInstallerSha256")
                .and_then(|v| v.as_str().map(str::to_string)),
            Some(expected_sha.clone())
        );

        let locked = verify_and_lock_staged_installer(
            &zip_path,
            &expected_sha,
            "ed25519_verified",
            true,
            None,
        )
        .expect("lock and verify zip");

        #[cfg(windows)]
        {
            // 持 FILE_SHARE_READ 锁期间：并发写入必须失败，并发只读及 WinVerifyTrust 必须可正常读取
            assert!(
                fs::OpenOptions::new().write(true).open(&zip_path).is_err(),
                "holding FILE_SHARE_READ must block concurrent writers"
            );
            assert!(
                fs::remove_file(&zip_path).is_err(),
                "holding FILE_SHARE_READ must block concurrent deletion"
            );
            assert!(fs::OpenOptions::new().read(true).open(&zip_path).is_ok());
        }
        drop(locked);

        // 2. 篡改文件内容后，verify_and_lock_staged_installer 必须检测 SHA-256 失配并拒绝
        fs::write(&zip_path, b"TAMPERED_PAYLOAD").expect("tamper zip");
        let err = verify_and_lock_staged_installer(
            &zip_path,
            &expected_sha,
            "ed25519_verified",
            true,
            None,
        )
        .expect_err("tampered payload must fail");
        assert_eq!(err, "staged_installer_sha256_mismatch");

        // 3. 缺失或畸形 SHA-256 必须 fail-closed
        let missing_err = verify_and_lock_staged_installer(
            &zip_path,
            "",
            "ed25519_verified",
            true,
            None,
        )
        .expect_err("empty sha must fail");
        assert_eq!(missing_err, "missing_or_invalid_staged_sha256");

        // 4. `.exe` 在 `FILE_SHARE_READ` 锁定下仍可执行 `inspect_authenticode_for_update_policy`
        #[cfg(windows)]
        {
            let exe_path = tmp_dir.join("Tools3000-v1.7.26-Setup.exe");
            fs::write(&exe_path, b"MZ_FAKE_EXE_FOR_LOCK_CHECK").expect("write exe");
            let exe_sha = t3k_update::compute_sha256_hex(b"MZ_FAKE_EXE_FOR_LOCK_CHECK");
            let locked_exe = verify_and_lock_staged_installer(
                &exe_path,
                &exe_sha,
                "ed25519_verified",
                false,
                Some(&exe_path),
            )
            .expect("lock and inspect unsigned test exe with unsigned host");
            drop(locked_exe);

            // 若信任模式要求公信 CA，无签名 `.exe` 必须拒绝
            let ca_err = verify_and_lock_staged_installer(
                &exe_path,
                &exe_sha,
                "public_ca_only",
                false,
                Some(&exe_path),
            )
            .expect_err("unsigned exe cannot satisfy public_ca_only");
            assert_eq!(ca_err, "target_no_signature");
        }

        clear_staged_installer_state(&cfg);
        assert_eq!(
            cfg.get_value("/update/stagedInstallerSha256")
                .and_then(|v| v.as_str().map(str::to_string)),
            Some(String::new())
        );

        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn portable_updater_hardening_escapes_curved_quotes_and_uses_private_create_new_script() {
        assert_eq!(escape_ps_single_quoted("a'b\u{2018}c\u{2019}d\r\n"), "a''b\u{2018}\u{2018}c\u{2019}\u{2019}d");
        let enc = encode_powershell_utf16le_base64("Write-Host 'ok'");
        assert!(!enc.is_empty());
        assert!(enc.is_ascii());

        #[cfg(windows)]
        {
            let ps = resolve_system_powershell_exe().expect("system powershell.exe");
            assert!(ps.is_absolute());
            assert!(
                ps.to_string_lossy()
                    .to_ascii_lowercase()
                    .ends_with(r"\system32\windowspowershell\v1.0\powershell.exe")
            );
        }

        let tmp = std::env::temp_dir().join(format!("t3k_upd_priv_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let p1 = create_private_updater_script_file(&tmp, "# script1").expect("create1");
        let p2 = create_private_updater_script_file(&tmp, "# script2").expect("create2");
        assert_ne!(p1, p2);
        assert!(p1.is_file());
        assert!(p2.is_file());
        let _ = fs::remove_dir_all(&tmp);
    }
}
